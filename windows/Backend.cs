// Built with the Windows .NET Framework compiler. The UI and the native
// preview never exchange pixel buffers. Each job owns a fresh USB worker.
using System;
using System.IO;
using System.Text;
using System.Linq;
using System.Threading;
using System.Diagnostics;
using System.Reflection;
using System.Security.Cryptography;
using System.Text.RegularExpressions;
using System.Windows;
using Microsoft.Win32;

internal sealed class Phone {
    internal string Key, Model, Version, Trust, Developer, Image, Filter;
    internal bool Touch, Display, Screenshots;
    internal bool Is18 { get { return Version.StartsWith("18.",StringComparison.Ordinal); } }
    internal bool Is27 { get { return Version.StartsWith("27.",StringComparison.Ordinal); } }
    internal bool Trusted { get { return Trust=="Trusted"; } }
    internal bool Allowed { get { return Trusted && (Is18 || Is27); } }
    internal bool CanMount { get { return Allowed && Developer=="yes" && Image=="no" && !Touch; } }
    internal bool Ready { get { return Allowed && Developer=="yes" && Touch; } }

    internal string Next {
        get {
            if (!Trusted) return Trust=="Untrusted" || Trust=="Denied" ? "pair" : "unlock";
            if (!Allowed) return "unsupported";
            if (Developer=="no") return "reveal";
            if (CanMount) return "mount";
            if (!Ready) return "refresh";
            if (Is27) return Display ? "display" : "pad";
            if (Filter=="ready") return "quicktime";
            if (Filter=="absent") return "filter";
            return Screenshots ? "compat" : "pad";
        }
    }
    internal static Phone Parse(string row) {
        string[] f=row.Split('|');
        if(f.Length!=11 || f[0]!="@phone" || !Regex.IsMatch(f[1],@"\A[a-f0-9]{64}\z"))
            throw new InvalidDataException("Invalid USB status / 无法读取设备状态");
        return new Phone { Key=f[1],Model=f[2],Version=f[3],Trust=f[4],Developer=f[5],Image=f[6],
            Touch=f[7]=="true",Display=f[8]=="true",Screenshots=f[9]=="true",Filter=f[10] };
    }
}

internal sealed class Result {
    internal int Code;
    internal string Record="", Error="";
    internal bool NoTicket, NeedVideo, Offline, ParentFailed, ParentBlocked;
}

internal sealed class Backend {
    internal static readonly string Dir=AppDomain.CurrentDomain.BaseDirectory;
    static readonly string Worker=Path.Combine(Dir,"runtime","AgentMobile.Usb.exe");
    static readonly string Self=Assembly.GetExecutingAssembly().Location;
    readonly object gate=new object();
    internal Comparison Trial;
    Process running;
    bool stop;

    internal static string Quote(string path) {
        if (String.IsNullOrWhiteSpace(path) || path.IndexOf('"')>=0) throw new ArgumentException("Invalid folder");
        return "\"" + path.TrimEnd('\\') + "\\.\"";
    }
    static FileStream CheckedWorker() {
        var f=new FileStream(Worker,FileMode.Open,FileAccess.Read,FileShare.Read);
        try {
            using(var sha=SHA256.Create()) {
                if(f.Length>64*1024*1024 || BitConverter.ToString(sha.ComputeHash(f)).Replace("-","")!=Build.WorkerHash)
                    throw new InvalidDataException("USB engine changed. Extract the full ZIP again. / USB 组件校验失败，请重新解压完整安装包。");
            }
            return f;
        } catch { f.Dispose();throw; }
    }
    // Only ever send one small control word; closing stdin also requests cleanup.
    internal void Send(string word) {
        lock(gate) {
            if(word=="stop")stop=true;
            else if(stop)return;
            try { if(running!=null)running.StandardInput.WriteLine(word); }
            catch(IOException){} catch(InvalidOperationException){}
        }
    }
    static void Read(Process p,Result r,string line,Action<string> update,Action<bool> hold) {
        if(String.IsNullOrEmpty(line))return;
        if(line.StartsWith("@phone|") || line.StartsWith("@count|") || line.StartsWith("@list|"))r.Record=line;
        else if(line=="@parent-failed")r.ParentFailed=true;
        else if(line=="@parent-blocked")r.ParentBlocked=true;
        else if(line=="@ticket")r.NoTicket=true;
        else if(line=="@video-unavailable")r.NeedVideo=true;
        else if(line.StartsWith("Apple USB unavailable"))r.Offline=true;
        else if(line.StartsWith("Error / "))r.Error=line.Substring(0,Math.Min(line.Length,420));
        else if(line.StartsWith("@hold|") && hold!=null)hold(line=="@hold|true");
        else if(update!=null && (line.StartsWith("Parent video") || line.StartsWith("Rust USBMux") ||
             line=="@apple_retry" || line.StartsWith("Apple USBMux ready") || line.StartsWith("Touch ready") || line.StartsWith("View only") ||
             line.StartsWith("Restoring USB") || line.StartsWith("Video path WinUSB") ||
             line.StartsWith("Apple USB responsive") || line.StartsWith("Download /") ||
             line.StartsWith("Mounting /") || line.StartsWith("Video ready") ||
             line.StartsWith("Release count") || line.StartsWith("Natural USB restore") ||
             line.StartsWith("USB mode request") || line.StartsWith("Cycle original") ||
             line.Contains("decode /") || line.Contains("capture /")))update(line);
    }

    internal Result Run(string args,int seconds,Action<string> update=null,Action<bool> hold=null) {
        if(Trial!=null)Trial.Begin();
        try{
            var result=ExecuteJob(args,seconds,update,hold);
            if(Trial!=null)Trial.End(result);
            return result;
        } catch(Exception e){if(Trial!=null)Trial.Abort(e is TimeoutException);throw;}
    }
    Result ExecuteJob(string args,int seconds,Action<string> update,Action<bool> hold) {
        var r=new Result();
        var info=new ProcessStartInfo(Worker,"--desktop "+args) {
            UseShellExecute=false,CreateNoWindow=true,WorkingDirectory=Path.GetDirectoryName(Worker),
            RedirectStandardInput=true,RedirectStandardOutput=true,RedirectStandardError=true,
            StandardOutputEncoding=new UTF8Encoding(false),StandardErrorEncoding=new UTF8Encoding(false)
        };
        using(CheckedWorker())
        using(var p=new Process {StartInfo=info}) {
            // Read both pipes even when the diagnostics panel is closed.
            object events=new object();
            DataReceivedEventHandler receive=delegate(object sender,DataReceivedEventArgs e) {
                lock(events){
                    if(Trial!=null)Trial.Line(e.Data,p);
                    Read(p,r,e.Data,update,hold);
                }
            };
            p.OutputDataReceived+=receive;
            p.ErrorDataReceived+=receive;
            p.Start();
            try {
                lock(gate){running=p;if(stop)Send("stop");}
                p.BeginErrorReadLine();p.BeginOutputReadLine();
                if(!p.WaitForExit(seconds*1000)) {
                    Send("stop");
                    if(!p.WaitForExit(90000))p.Kill();
                    if(p.WaitForExit(3000))p.WaitForExit();
                    throw new TimeoutException("USB timeout. Check the connection. / USB 操作超时，请检查连接。");
                }
                p.WaitForExit(); // Finish draining both redirected streams.
                r.Code=p.ExitCode;
                return r;
            } finally {lock(gate){running=null;}}
        }
    }
    internal static int Elevate(string action,Phone phone) {
        bool video=action=="bind" || action=="unbind";
        using(video?CheckedWorker():null) {
            var info=new ProcessStartInfo(video?Worker:Self,(video?"--desktop ":"--driver ")+action+" "+phone.Key) {
                UseShellExecute=true,Verb="runas",WorkingDirectory=Environment.SystemDirectory,
                WindowStyle=ProcessWindowStyle.Hidden
            };
            using(var p=Process.Start(info)) {
                if(p==null || !p.WaitForExit(240000))
                    throw new TimeoutException("Check administrator prompt and verify before retrying. / 请检查管理员窗口，重新验证后再试。");
                return p.ExitCode;
            }
        }
    }
}

// Share the signed-file checks, scoped snapshot and rollback code with the
// standalone filter manager. The desktop never runs its console menu.
internal static partial class Setup {
    // Keep the original setup journal intact. One additional iPhone may share
    // the verified service. Removing that phone never removes the service.
    const string Extra=Journal+@"\ComparisonPhone";
    static bool Secondary(string id){return ValidId(id) && Same(Value(Extra,"Parent") as string,id);}
    static void CheckOwner(){
        string owner=Value(Journal,"Parent") as string;
        string service=Services+"libusb0";
        Require(ValidId(owner) && Same(Value(Journal,"Version") as string,SysHash) &&
            Created("ServiceCreated") && Created("FileCreated") &&
            Ours(Filters(Devices+owner,"UpperFilters")) &&
            Same(Value(service,"DisplayName") as string,Title) && Same(Value(service,"ImagePath") as string,Driver) &&
            Convert.ToInt32(Value(service,"Type"))==1 && Digest(File.ReadAllBytes(Sys))==SysHash,
            "Original setup changed / 原驱动记录或服务已变化");
        CheckFiles();
    }
    internal static void VerifyDesktop(){
        string id=Target();
        if(!Secondary(id)){Verify();return;}
        CheckOwner();
        Require(Same(id,Target()) && Ours(Filters(Devices+id,"UpperFilters")) && Running(),
            "Filter not active / 过滤器未加载");
    }
    static void DetachExtra(string id){
        Require(Secondary(id) && Same(Value(Extra,"Version") as string,SysHash) && Same(Target(),id),
            "Check second phone / 请核对第二部手机");
        var upper=Filters(Devices+id,"UpperFilters");
        if(Ours(upper)){Change(id,false);Restart(id,"Verify");}
        else Require(upper.Length==0,"Changed filter / 过滤器已变化");
        LM.DeleteSubKey(Extra);
    }
    static void AttachExtra(string id,bool is27){
        CheckOwner();
        Require(!Exists(Extra) && !Same(Value(Journal,"Parent") as string,id) &&
            (is27 || Same(Value(Journal,"Platform") as string,"27")),
            "Check existing setup / 请先核对已有设备的绑定");
        Require(Filters(Devices+id,"UpperFilters").Length==0 && Same(Target(),id),
            "Phone changed or already filtered / 设备变化或已绑定");
        using(var k=LM.CreateSubKey(Extra)){
            k.SetValue("Parent",id);k.SetValue("Version",SysHash);k.SetValue("Platform",is27?"27":"18");
            k.SetValue("OriginalUpper",new string[0],RegistryValueKind.MultiString);k.Flush();
        }
        bool attached=false;
        try{
            Require(Same(Target(),id),"Phone changed / 手机已变化");
            Change(id,true);
            attached=true;
            Restart(id,"Verify");
            for(int i=0;i<15;i++){
                Thread.Sleep(1000);
                try{if(Same(Target(),id) && Running() && Ours(Filters(Devices+id,"UpperFilters")))return;}
                catch(InvalidOperationException){}
            }
            throw new InvalidOperationException("Verify after reconnect / 请重新连接后验证");
        }catch(PendingRestart){throw;}catch{
            if(attached)DetachExtra(id);
            else if(Secondary(id) && Filters(Devices+id,"UpperFilters").Length==0)LM.DeleteSubKey(Extra);
            throw;
        }
    }
    // Configuration 3 hides the video interface. A missing service is only
    // an onboarding hint. Always inspect the live, matched child before UAC.
    internal static bool VideoSetupNeeded(){
        const string path=Devices+@"USB\VID_05AC&PID_12A8&MI_02";
        try {
            return !Exists(path) || !Keys(path).Any(n=>Same(Value(path+"\\"+n,"Service") as string,"WinUSB"));
        }catch(UnauthorizedAccessException){return false;}
         catch(System.Security.SecurityException){return false;}
         catch(IOException){return false;}
    }
    static string Token(string id) {
        return Digest(Encoding.ASCII.GetBytes(id.Substring(Parent.Length).Replace("-","").ToUpperInvariant()));
    }
    internal static int DriverJob(string action,string expected) {
        try {
            Require(Admin(),"Administrator required / 需要管理员权限");
            using(var gate=new Mutex(false,@"Global\AgentMobileFilterSetupV1")) {
                Require(gate.WaitOne(0),"Driver operation in progress / 安装正在进行");
                try {
                    string id=Target();
                    Require(Token(id)==expected,"Phone changed / 手机已变化");
                    if(action=="filter" || action=="filter27"){
                        bool newer=action=="filter27";
                        if(Exists(Journal))AttachExtra(id,newer);
                        else {
                            try{Install(id);}
                            finally{
                                if(Same(Value(Journal,"Parent") as string,id)){
                                    using(var k=LM.OpenSubKey(Journal,true))k.SetValue("Platform",newer?"27":"18");
                                }
                            }
                        }
                    }
                    else {
                        bool second=Secondary(id);
                        Require(action=="rollback" && (second || Same(Value(Journal,"Parent") as string,id)),"Snapshot mismatch / 设备与快照不符");
                        Require(second || !Exists(Extra),"Remove second phone first / 请先接回第二部手机并撤销其父驱动绑定");
                        if(second && Same(Value(Extra,"Platform") as string,"27")){
                            DetachExtra(id);return 0;
                        }
                        // A video child may be absent while the phone is in configuration 3.
                        string path=Devices+@"USB\VID_05AC&PID_12A8&MI_02";
                        if(Exists(path))foreach(string node in Keys(path)) {
                            var guids=Filters(path+"\\"+node+@"\Device Parameters","DeviceInterfaceGUIDs");
                            Require(!guids.Any(x=>Same(x,"{F87B3460-3E70-48B9-96EB-4C41906547CA}")),
                                "Remove the video binding first / 请先撤销独立视频绑定");
                        }
                        if(second)DetachExtra(id);else Restore();
                    }
                } finally {gate.ReleaseMutex();}
            }
            return 0;
        } catch(PendingRestart){return RebootRequired;}
        catch(Exception e){MessageBox.Show(e.Message,"AgentMobile · USB",MessageBoxButton.OK,MessageBoxImage.Warning);return 1;}
    }
}
