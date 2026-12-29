// Build for .NET Framework x64. No class filters or changes to child interfaces.
using System;
using System.IO;
using System.Linq;
using System.Management;
using System.Text;
using System.Diagnostics;
using System.ComponentModel;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading;
using Microsoft.Win32;

internal static partial class Setup {
    const string Parent = @"USB\VID_05AC&PID_12A8\";
    const string Devices = @"SYSTEM\CurrentControlSet\Enum\";
    const string Services = @"SYSTEM\CurrentControlSet\Services\";
    const string Journal = @"SOFTWARE\AgentMobile\QuickTimeFilterV1";
    const string Driver = @"System32\drivers\libusb0.sys";
    const string Title = "AgentMobile USB v7 - libusb0 1.4.0.2";
    const string SysHash = "cda0070fe4f7c5de5d3bb06fa6d7e29e6f6740c0f2fa319fb5c1af235d78d616";
    const string DllHash = "0cd18719d5701e9cc642fc93a83f13830931d6f29f664fedbdf212bcb7c349bd";
#if DESKTOP
    static readonly string Home = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "runtime");
#else
    static readonly string Home = AppDomain.CurrentDomain.BaseDirectory;
#endif
    static readonly string SystemDir = Environment.SystemDirectory;
    static readonly string Sys = Path.Combine(SystemDir, @"drivers\libusb0.sys");
    static readonly RegistryKey LM = Registry.LocalMachine;
    const int Upper = 0x11;

    [StructLayout(LayoutKind.Sequential)]
    struct Info { public int Size; public Guid Class; public uint Node; public IntPtr Reserved; }
    [DllImport("setupapi.dll", SetLastError=true)]
    static extern IntPtr SetupDiCreateDeviceInfoList(IntPtr cls, IntPtr wnd);
    [DllImport("setupapi.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool SetupDiOpenDeviceInfoW(IntPtr list,string id,IntPtr wnd,uint flags,ref Info info);
    [DllImport("setupapi.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr list,ref Info info,int prop,byte[] value,int size);
    [DllImport("setupapi.dll")]
    static extern bool SetupDiDestroyDeviceInfoList(IntPtr list);

    static void Require(bool ok,string reason) { if(!ok) throw new InvalidOperationException(reason); }
    static void Log(string s) { Console.WriteLine(s); }
    static string Digest(byte[] bytes) {
        using(var sha=SHA256.Create()) return BitConverter.ToString(sha.ComputeHash(bytes)).Replace("-","").ToLowerInvariant();
    }
    static bool ValidId(string id) {
        return id!=null && id.StartsWith(Parent,StringComparison.OrdinalIgnoreCase)
            && Regex.IsMatch(id.Substring(Parent.Length),@"\A[0-9A-Fa-f-]{16,48}\z");
    }
    static object Value(string key,string name) {
        using(var k=LM.OpenSubKey(key)) return k==null?null:k.GetValue(name,null,RegistryValueOptions.DoNotExpandEnvironmentNames);
    }
    static bool Exists(string key) { using(var k=LM.OpenSubKey(key)) return k!=null; }
    static string[] Filters(string key,string name) {
        object v=Value(key,name);
        if(v==null)return new string[0];
        Require(v is string[],"Unexpected filter type / 过滤器格式异常");
        return (string[])v;
    }
    static bool Ours(string[] upper) {return upper.Length==1 && upper[0].Equals("libusb0",StringComparison.OrdinalIgnoreCase);}
    static void CheckBase(string id) {
        Require(ValidId(id) && String.Equals(Value(Devices+id,"Service") as string,"usbccgp",StringComparison.OrdinalIgnoreCase),"Unexpected parent / 父设备不匹配");
        var lower=Filters(Devices+id,"LowerFilters");
        Require(lower.Length==1 && lower[0].Equals("AppleLowerFilter",StringComparison.OrdinalIgnoreCase),"Unexpected lower filters / 下层过滤器已变化");
    }
    static string Query(string query) {
        using(var s=new ManagementObjectSearcher(query)) {
            s.Options.Timeout=TimeSpan.FromSeconds(15);
            using(var results=s.Get()) {
                var rows=results.Cast<ManagementObject>().Where(row=>ValidId((string)row["DeviceID"])).ToArray();
                Require(rows.Length==1 && Convert.ToInt32(rows[0]["ConfigManagerErrorCode"])==0,"Connect one working phone / 只连接一台正常的 iPhone");
                return (string)rows[0]["DeviceID"];
            }
        }
    }
    static string Target(){
        var id=Query(@"SELECT DeviceID,ConfigManagerErrorCode FROM Win32_PnPEntity WHERE Present=True");
        CheckBase(id);
        return id;
    }
    static bool Same(string a,string b){return String.Equals(a,b,StringComparison.OrdinalIgnoreCase);}
    const int RebootRequired=3010;
    sealed class PendingRestart : Exception {
        public PendingRestart(string action):base(action){}
    }
    static bool NeedsRestart(int code,bool deviceRestart){
        return deviceRestart && code==RebootRequired;
    }
    static string Run(string exe,string args,string input,int seconds,string resume=null){
        var start=new ProcessStartInfo(exe,args){UseShellExecute=false,CreateNoWindow=true,RedirectStandardOutput=true,RedirectStandardError=true,RedirectStandardInput=true,WorkingDirectory=SystemDir};
        using(var p=Process.Start(start)){
            var output=p.StandardOutput.ReadToEndAsync();
            var error=p.StandardError.ReadToEndAsync();
            if(input!=null)p.StandardInput.Write(input);
            p.StandardInput.Close();
            if(!p.WaitForExit(seconds*1000)){p.Kill();throw new Exception(Path.GetFileName(exe)+" timeout / 超时");}
            if(NeedsRestart(p.ExitCode,resume!=null))throw new PendingRestart(resume);
            Require(p.ExitCode==0,Path.GetFileName(exe)+" failed / 返回错误 "+p.ExitCode);
            return output.Result;
        }
    }
    static bool Trusted18(string id,string report){
        return ValidId(id) && Regex.Matches(report,@"(?m)^ +device +").Count==1 &&
            Regex.IsMatch(report,@"(?im)^ +device +\.\.\."+id.Substring(id.Length-4)+@"\s*$") &&
            Regex.IsMatch(report,@"(?m)^ +iOS +18\.") && Regex.IsMatch(report,@"(?m)^ +trust +Trusted\s*$");
    }
    [StructLayout(LayoutKind.Sequential)]
    struct TrustFile { public int Size; public IntPtr Path, File, Subject; }
    [StructLayout(LayoutKind.Sequential)]
    struct TrustData {
        public int Size;
        public IntPtr Policy, Client;
        public int UI, Revocation, Choice;
        public IntPtr File;
        public int Action;
        public IntPtr State, Url;
        public int Flags, Context;
        public IntPtr Settings;
    }
    [DllImport("wintrust.dll",ExactSpelling=true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    static extern int WinVerifyTrust(IntPtr window,ref Guid action,ref TrustData data);
    static int Trust(string file){
        var action=new Guid("00AAC56B-CD44-11D0-8CC2-00C04FC295EE");
        var info=new TrustFile{Size=Marshal.SizeOf(typeof(TrustFile)),Path=Marshal.StringToHGlobalUni(file)};
        var data=new TrustData{Size=Marshal.SizeOf(typeof(TrustData)),UI=2,Choice=1};
        try{
            data.File=Marshal.AllocHGlobal(info.Size);
            Marshal.StructureToPtr(info,data.File,false);
            return WinVerifyTrust(new IntPtr(-1),ref action,ref data);
        }finally{
            Marshal.FreeHGlobal(data.File);
            Marshal.FreeHGlobal(info.Path);
        }
    }
    static void CheckFiles(){
        foreach(string name in new[]{"libusb0.sys","libusb0.dll"}){
            string file=Path.Combine(Home,name);
            Require(Digest(File.ReadAllBytes(file))==(name.EndsWith("sys")?SysHash:DllHash),"File mismatch / 文件校验失败 "+name);
            int trust=Trust(file);
            Require(trust==0,name+" WinVerifyTrust failed / 签名验证失败 0x"+trust.ToString("X8"));
        }
        Log("Windows signature + SHA256 OK / 签名及哈希通过");
    }
    static void Change(string id,bool add){
        Require(ValidId(id),"Invalid device / 设备标识异常");
        var list=SetupDiCreateDeviceInfoList(IntPtr.Zero,IntPtr.Zero);
        if(list==new IntPtr(-1))throw new Win32Exception();
        try{
            var info=new Info{Size=Marshal.SizeOf(typeof(Info))};
            if(!SetupDiOpenDeviceInfoW(list,id,IntPtr.Zero,0,ref info)) throw new Win32Exception();
            var old=Filters(Devices+id,"UpperFilters");
            Require(add?old.Length==0:Ours(old),"Filter list changed / 过滤器已变化，停止写入");
            byte[] data=add?Encoding.Unicode.GetBytes("libusb0\0\0"):null;
            if(!SetupDiSetDeviceRegistryPropertyW(list,ref info,Upper,data,data==null?0:data.Length))throw new Win32Exception();
            var now=Filters(Devices+id,"UpperFilters");
            Require(add?Ours(now):now.Length==0,"Filter write failed / 未确认过滤器修改");
        }finally{SetupDiDestroyDeviceInfoList(list);}
    }
    static void Restart(string id,string resume){
        Require(ValidId(id),"Invalid target");
        Run(Path.Combine(SystemDir,"pnputil.exe"),"/restart-device \""+id+"\"",null,40,resume);
    }
    static void Sc(string args){Run(Path.Combine(SystemDir,"sc.exe"),args,null,25);}
    static bool Running(){
        using(var s=new ManagementObjectSearcher("SELECT State FROM Win32_SystemDriver WHERE Name='libusb0'")){
            s.Options.Timeout=TimeSpan.FromSeconds(10);
            using(var r=s.Get()) return r.Cast<ManagementObject>().Any(x=>Same(x["State"] as string,"Running"));
        }
    }
    static bool References(string key){
        return new[]{"UpperFilters","LowerFilters"}.Any(n=>Filters(key,n).Any(v=>Same(v,"libusb0")))
            || Same(Value(key,"Service") as string,"libusb0");
    }
    static string[] Keys(string path){
        using(var key=LM.OpenSubKey(path)){
            Require(key!=null,"Cannot verify USB dependencies / 无法确认 USB 依赖");
            return key.GetSubKeyNames();
        }
    }
    static void CheckShared(){
        string classes=@"SYSTEM\CurrentControlSet\Control\Class\";
        foreach(var k in Keys(classes))Require(!References(classes+k),"Shared class filter / 存在类过滤器");
        string usb=Devices+@"USB\";
        foreach(var model in Keys(usb)){
            string path=usb+model+@"\";
            foreach(var node in Keys(path))Require(!References(path+node),"Shared USB dependency / 存在 USB 依赖");
        }
    }
    static void Mark(string name){
        using(var j=LM.OpenSubKey(Journal,true)){j.SetValue(name,1);j.Flush();}
    }
    static bool Created(string name){return Convert.ToInt32(Value(Journal,name))==1;}
    static void Install(string id){
        CheckBase(id);
        Require(!Exists(Journal),"Previous setup found / 已有记录，请先回退");
        Require(Filters(Devices+id,"UpperFilters").Length==0,"Parent already filtered / 父设备已有过滤器");
        Require(!File.Exists(Sys) && !new[]{"libusb0","libusbd","libusbK","UsbDk"}.Any(n=>Exists(Services+n)),"Existing driver / 已存在相关驱动，不覆盖");
        CheckShared();
        CheckFiles();
        Require(Same(id,Target()),"Phone changed / 手机已变化");
        using(var j=LM.CreateSubKey(Journal)){
            j.SetValue("Parent",id); j.SetValue("OriginalUpper",new string[0],RegistryValueKind.MultiString);
            j.SetValue("OriginalLower",Filters(Devices+id,"LowerFilters"),RegistryValueKind.MultiString);
            j.SetValue("OriginalService","usbccgp"); j.SetValue("OriginalInfKey",(string)Value(Devices+id,"Driver"));
            j.SetValue("Version",SysHash);j.Flush();
        }
        try{
            Log("Snapshot ready / 已保存父设备快照");
            var bytes=File.ReadAllBytes(Path.Combine(Home,"libusb0.sys"));
            Require(Digest(bytes)==SysHash,"Driver changed");
            using(var f=new FileStream(Sys,FileMode.CreateNew,FileAccess.Write,FileShare.None)){f.Write(bytes,0,bytes.Length);f.Flush(true);}
            Mark("FileCreated");
            Require(Digest(File.ReadAllBytes(Sys))==SysHash,"Driver copy failed");
            Sc("create libusb0 type= kernel start= demand error= normal binPath= "+Driver+" DisplayName= \""+Title+"\"");
            Mark("ServiceCreated");
            Require(Same(id,Target()),"Phone changed");
            Change(id,true);
            Log("Restarting this phone / 正在重新连接这一部手机");
            Restart(id,"2-Verify.cmd");
            for(int i=0;i<15;i++){
                Thread.Sleep(1000);
                try{
                    if(Same(Target(),id) && Running() && Ours(Filters(Devices+id,"UpperFilters"))){
                        Log("Installed / 过滤驱动已加载，请先运行模式 9");return;
                    }
                }catch(InvalidOperationException){}
            }
            throw new Exception("Driver not ready / 未确认驱动加载");
        }catch(PendingRestart){throw;}catch{
            Log("Setup failed. Rolling back / 安装未通过，尝试回退");
            try{Restore();}catch(PendingRestart){throw;}catch(Exception e){Log("Rollback incomplete / 回退未完成 "+e.Message);}
            throw;
        }
    }
    static void Verify(){
        var id=Value(Journal,"Parent") as string;
        Require(ValidId(id) && Same(Value(Journal,"Version") as string,SysHash) &&
                Created("FileCreated") && Created("ServiceCreated"),"No installation snapshot / 无安装快照");
        CheckFiles();
        Require(Same(Target(),id) && Ours(Filters(Devices+id,"UpperFilters")) &&
                Digest(File.ReadAllBytes(Sys))==SysHash && Running(),
                "Driver not ready / 未确认原手机驱动已加载，请勿运行模式 10");
        Log("Verified / 已确认驱动运行，请先运行模式 9");
    }
    static void Restore(){
        string id=Value(Journal,"Parent") as string;
        Require(ValidId(id) && Same(Value(Journal,"Version") as string,SysHash),"No matching backup / 无匹配快照");
        var key=Devices+id;
        Require(Exists(key),"Reconnect original phone / 请接回原来的手机");
        var upper=Filters(key,"UpperFilters");
        if(Ours(upper)){
            Change(id,false);
            Log("Filter detached / 已撤销绑定");
            Restart(id,"3-Rollback.cmd");
        }else Require(upper.Length==0,"Other filters detected / 过滤器已变化，保留现场");
        CheckShared();
        var service=Services+"libusb0";
        if(File.Exists(Sys))Require(Created("FileCreated") && Digest(File.ReadAllBytes(Sys))==SysHash,"Driver file changed / 保留现有文件");
        if(Exists(service)){
            Require(Created("ServiceCreated") && Same(Value(service,"DisplayName") as string,Title) && Same(Value(service,"ImagePath") as string,Driver)
                    && Convert.ToInt32(Value(service,"Type"))==1,"Service changed / 保留现有服务");
            for(int n=0;n<10 && Running();n++)Thread.Sleep(1000);
            Require(!Running(),"Driver still active. Restart Windows and retry removal / 驱动仍在用，重启后再运行回退");
            Sc("delete libusb0");
            Require(!Exists(service),"Service pending removal / 服务待删除，重启后重试回退");
        }
        if(File.Exists(Sys))File.Delete(Sys);
        LM.DeleteSubKey(Journal);
        Log("Rollback complete / 已撤销本工具的驱动变更，请重新插拔并验证模式 4 和 5");
    }
    static bool Admin(){
        return new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
    }
    static void Test(){
        string id=Parent+"ABCDEF0011223344";
        string r="  device          ...3344\r\n  iOS             18.7.8 (Supported)\r\n  trust           Trusted\r\n";
        Require(Trusted18(id,r) && !Trusted18(id,r+r) && !Trusted18(id,r.Replace("18.","27.")) &&
                !Trusted18(id,r.Replace("Trusted","Unknown")) && !Trusted18(id,r.Replace("3344","9988")) &&
                !ValidId(id+"\\other") && !ValidId(id.Replace("12A8","12A8&MI_01")),"Selection");
        Require(!Ours(new[]{"other","libusb0"}) && Ours(new[]{"libusb0"}) && !Ours(new string[0]),"Filter protection");
        Require(Marshal.SizeOf(typeof(Info))==32,"x64 ABI");
        Require(!ValidId(Parent+"bad") && !Trusted18(id,"No phone") && !Ours(new string[0]),"Negative cases");
        Require(NeedsRestart(3010,true) && !NeedsRestart(3010,false) &&
                !NeedsRestart(0,true) && !NeedsRestart(5,true),"PnP restart status");
        Require(Upper==17 && Encoding.Unicode.GetBytes("libusb0\0\0").Length==18,"Property encoding");
        Require(Trust(typeof(Setup).Assembly.Location)!=0,"Unsigned file incorrectly trusted");
        Log("Synthetic tests passed. Unsigned manager rejected by WinVerifyTrust.");
    }
    static int Main(string[] args){
        try{
            if(args.Length==1 && args[0]=="verify-files"){CheckFiles();return 0;}
            if(args.Length==1 && args[0]=="test"){Test();return 0;}
            Require(Environment.Is64BitProcess && args.Length>=1,"Use Install.cmd or Rollback.cmd / 请使用安装或回退入口");
            if(args.Length==1 && args[0]=="verify"){Verify();return 0;}
            bool install=args[0]=="install";
            Require(install || args[0]=="rollback","Unknown action");
            if(args.Length==1){
                string token="remove";
                if(install){
                    Require(!Admin(),"Start normally, not elevated / 请普通双击安装入口，程序稍后请求管理员授权");
                    string id=Target();
                    string report=Run(Path.Combine(Home,"iphone-test.exe"),"","4\r\n\r\n",80);
                    Require(Trusted18(id,report) && Same(id,Target()),"Need exactly one trusted iOS 18 phone / 仅连接一部已信任的 iOS 18 手机，先验证模式 4");
                    token=Digest(Encoding.UTF8.GetBytes(id));
                    Log("Trusted iOS 18 / 已确认 iOS 18");
                }
                var p=new ProcessStartInfo(typeof(Setup).Assembly.Location,args[0]+" "+token){UseShellExecute=true,Verb="runas",WorkingDirectory=SystemDir};
                using(var proc=Process.Start(p)){proc.WaitForExit();return proc.ExitCode;}
            }
            Require(args.Length==2 && Admin(),"Administrator required / 需要管理员权限");
            using(var gate=new Mutex(false,@"Global\AgentMobileFilterSetupV1")){
                Require(gate.WaitOne(0),"Setup already running / 操作进行中");
                try{
                    if(install){
                        var id=Target();
                        Require(args[1]==Digest(Encoding.UTF8.GetBytes(id)),"Target changed / 目标已改变");
                        Install(id);
                    }else Restore();
                }finally{gate.ReleaseMutex();}
            }
            return 0;
        }catch(PendingRestart pending){
            Log("3010 - Restart Windows / 已保留快照，请保存工作，重启电脑后连接原手机，运行 "+pending.Message);
            return RebootRequired;
        }catch(Exception e){Log("STOP / 已停止 "+e.Message);return 1;}
        finally{if(args.Length==2 && !Console.IsInputRedirected){Log("Enter to exit / 回车退出");Console.ReadLine();}}
    }
}
