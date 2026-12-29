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
             line.StartsWith("Apple USBMux ready") || line.StartsWith("Touch ready") || line.StartsWith("View only") ||
             line.StartsWith("Restoring USB") || line.StartsWith("Video path WinUSB") ||
             line.StartsWith("Apple USB responsive") || line.StartsWith("Download /") ||
             line.StartsWith("Mounting /") || line.StartsWith("Video ready") ||
             line.StartsWith("Release count") || line.StartsWith("Natural USB restore") ||
             line.StartsWith("USB mode request") || line.StartsWith("Cycle original") ||
             line.Contains("decode /") || line.Contains("capture /")))update(line);
    }

    internal Result Run(string args,int seconds,Action<string> update=null,Action<bool> hold=null) {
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
                lock(events)Read(p,r,e.Data,update,hold);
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
    internal static void VerifyDesktop(){Verify();}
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
                    if(action=="filter")Install(id);
                    else {
                        Require(action=="rollback" && Same(Value(Journal,"Parent") as string,id),"Snapshot mismatch / 设备与快照不符");
                        // A video child may be absent while the phone is in configuration 3.
                        string path=Devices+@"USB\VID_05AC&PID_12A8&MI_02";
                        if(Exists(path))foreach(string node in Keys(path)) {
                            var guids=Filters(path+"\\"+node+@"\Device Parameters","DeviceInterfaceGUIDs");
                            Require(!guids.Any(x=>Same(x,"{F87B3460-3E70-48B9-96EB-4C41906547CA}")),
                                "Remove the video binding first / 请先撤销独立视频绑定");
                        }
                        Restore();
                    }
                } finally {gate.ReleaseMutex();}
            }
            return 0;
        } catch(PendingRestart){return RebootRequired;}
        catch(Exception e){MessageBox.Show(e.Message,"AgentMobile · USB",MessageBoxButton.OK,MessageBoxImage.Warning);return 1;}
    }
}
