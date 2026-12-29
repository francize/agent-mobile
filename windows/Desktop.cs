using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using System.Text.RegularExpressions;

internal sealed partial class Desktop {
    static bool Chinese=CultureInfo.CurrentUICulture.TwoLetterISOLanguageName=="zh";
    static string L(string en,string zh){return Chinese?zh:en;}
    readonly Window w;
    readonly DispatcherTimer timer=new DispatcherTimer {Interval=TimeSpan.FromSeconds(4)};
    readonly Queue<string> history=new Queue<string>();
    Phone phone;
    Backend active;
    Comparison observing;
    Comparison TrustRun {get{return observing??(trial!=null && trial.Parent?trial:null);}}
    bool busy,polling,closing,streaming,stopping,needsVideo,restart;
    string lastKey="", empty="", metrics="", fps="", route="";
    int generation;
    T Find<T>(string name) where T:class {return (T)w.FindName(name);}
    Button B(string name){return Find<Button>(name);}
    void Text(string name,string value){Find<TextBlock>(name).Text=value;}
    void Label(string name,string en,string zh){B(name).Content=L(en,zh);}
    void ButtonAction(string name,string action) {
        B(name).Click+=delegate {Execute(action);};
    }
    static Stream Resource(string name){return Assembly.GetExecutingAssembly().GetManifestResourceStream(name);}
    Desktop() {
        using(var stream=Resource("Shell.xaml"))w=(Window)XamlReader.Load(stream);
        using(var stream=Resource("Logo.png")){
            var image=BitmapFrame.Create(stream,BitmapCreateOptions.None,BitmapCacheOption.OnLoad);
            Find<Image>("Logo").Source=image;w.Icon=image;
        }
        Label("Refresh","Refresh","刷新设备");Label("Manage","Manage","设备管理");Label("Back","Back","返回");
        Label("Local","Choose DDI folder","选择本地镜像目录");Label("Download","Download DDI","下载并挂载");
        Label("Reveal","Show Developer Mode","显示开发者模式");
        Label("Filter","Install USB filter","安装 USB 过滤驱动");Label("Verify","Verify filter","验证驱动");
        Label("Bind","Prepare video","配置独立视频");Label("UndoVideo","Remove video binding","撤销视频绑定");
        Label("UndoFilter","Remove filter","撤销过滤驱动");Label("Notices","Third-party notices","第三方许可");
        Text("ToolsTitle",L("Device management","设备管理"));
        Text("ImageTitle",L("Developer image","开发者镜像"));
        Text("DriverTitle",L("iOS 18  ·  QuickTime USB","iOS 18  ·  QuickTime USB"));
        Text("DriverDetail",L("With the USB filter, try parent video or prepare independent video. To undo, remove the video binding first. Windows may ask to restart.","安装过滤驱动后可试父驱动投屏，或配置独立视频。回退时先撤销视频绑定。Windows 可能要求重启。"));
        Find<CheckBox>("Graceful").Content=L("Wait for natural USB recovery first (experimental, iOS 18)","优先等待 USB 自行恢复（实验，仅 iOS 18）");
        Text("ActivityTitle",L("Recent activity","本次运行记录"));
        Text("TrustLabel",L("Trust","电脑信任"));Text("ImageLabel",L("Developer image","开发者镜像"));
        Text("RouteLabel",L("Video","投屏通道"));
        B("Manage").Click+=delegate {Tools(true);};
        B("Back").Click+=delegate {Tools(false);};
        B("Start").Click+=delegate {
            if(streaming){Stop();return;}
            Execute(Next);
        };
        B("Alt").Click+=delegate {if(streaming){if(active!=null)active.Send("retry");}else Execute(phone!=null && phone.Is27?"gpu":"compat");};
        B("Notices").Click+=delegate {
            try {System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(Path.Combine(Backend.Dir,"NOTICE.txt")){UseShellExecute=true});}
            catch(Exception e){MessageBox.Show(w,e.Message,"AgentMobile");}
        };
        SetupComparison();
        B("RecordTrust").Click+=async delegate {
            var t=TrustRun;
            if(t==null || t.PromptRecorded)return;
            B("RecordTrust").IsEnabled=false;
            await Task.Run(()=>t.ObservePrompt());
            if(TrustRun==t && !closing){
                Status(t.Failed?L("Could not save the marker.","未能保存标记。"):L("Prompt time recorded. Respond on your phone.","已记录弹窗时间，请在手机上处理。"));
                Render();
            }
        };
        B("ParentTrial").Click+=delegate {if(phone!=null)Execute(phone.Filter=="absent"?"filter":"parent");};
        ButtonAction("Refresh","refresh");ButtonAction("Pad","pad");ButtonAction("Filter","filter");
        ButtonAction("Local","local");ButtonAction("Download","download");ButtonAction("Reveal","reveal");
        ButtonAction("Verify","verify");ButtonAction("Bind","bind");ButtonAction("UndoVideo","unbind");
        ButtonAction("UndoFilter","rollback");
        timer.Tick+=delegate {Poll();};
        w.Closing+=delegate(object sender,System.ComponentModel.CancelEventArgs e) {
            if(!busy)return;
            e.Cancel=true;closing=true;
            if(streaming)Stop();
            else Status(L("Finishing safely before closing…","请稍候，当前操作结束后将自动关闭…"));
        };
        w.Closed+=delegate{closing=true;timer.Stop();};
        Render();
    }
    void Tools(bool open) {
        Find<Grid>("HomePanel").Visibility=open?Visibility.Collapsed:Visibility.Visible;
        Find<Border>("ToolsPanel").Visibility=open?Visibility.Visible:Visibility.Collapsed;
        if(open)Find<TextBox>("History").ScrollToEnd();
    }
    string Next {get {
        if(phone==null)return "refresh";
        return needsVideo && phone.Next=="quicktime"?"bind":phone.Next;
    }}
    void Status(string text) {
        Text("Status",text); Find<TextBlock>("Status").ToolTip=text;
        history.Enqueue(DateTime.Now.ToString("HH:mm:ss")+"   "+text);
        while(history.Count>36)history.Dequeue();
        Find<TextBox>("History").Text=String.Join(Environment.NewLine,history);
    }
    void Header(string title,string tip,string button) {
        Text("Headline",title);Text("Hint",tip);B("Start").Content=button;
    }
    void Render() {
        bool has=phone!=null, connected=has && phone.Trusted, ios18=has && phone.Is18;
        bool prepared=has && phone.Ready, driver=has && phone.Allowed && phone.Filter=="ready";
        string dash="—";
        Text("Signal",streaming?L("USB session","USB 会话"):has?L("USB connected","USB 已连接"):L("Waiting for USB","等待 USB 连接"));
        Find<System.Windows.Shapes.Ellipse>("Light").Fill=connected?Brushes.Aquamarine:Brushes.LightSteelBlue;
        Text("Model",has && phone.Model.Length!=0?phone.Model:"iPhone");
        Text("Version",has && phone.Version.Length!=0?"iOS "+phone.Version:"iOS 18   /   iOS 27");
        Text("TrustValue",!has?dash:connected?L("Trusted","已信任"):L("Check phone","请查看手机"));
        Text("ImageValue",!connected?dash:phone.Developer=="no"?L("Developer Mode off","开发者模式未开"):
             phone.Touch?L("Ready","已就绪"):phone.Image=="no"?L("Not mounted","未挂载"):
             phone.Image=="yes"?L("Mounted","已挂载"):L("Unknown","待检查"));
        Text("RouteValue",streaming?route:Next=="bind"?L("Setup required","待配置"):!has?dash:ios18?driver?"QuickTime USB":L("Compatibility","兼容投屏"):
             phone.Is27 && phone.Display?"Display · CPU":dash);
        Text("ImageDetail",has && phone.Is27?
            L("iOS 27 uses the five Cryptex files and requires Apple signing. Existing images are preserved.","iOS 27 使用五个 Cryptex 文件，需要苹果在线签名。保留已有镜像。"):
            L("iOS 18 can reuse the iPhone’s signature. Choose the folder with the manifest, disk image and trust cache.","iOS 18 优先使用手机已有签名。请选择包含清单、磁盘镜像和信任缓存的目录。"));
        B("Compare").IsEnabled=B("Refresh").IsEnabled=B("Manage").IsEnabled=!busy;
        B("Local").IsEnabled=B("Download").IsEnabled=has && phone.CanMount;
        B("Reveal").IsEnabled=has && phone.Allowed && phone.Developer=="no";
        B("Filter").IsEnabled=has && phone.Allowed && phone.Filter=="absent";
        B("Bind").IsEnabled=B("UndoVideo").IsEnabled=ios18 && driver && connected;
        B("UndoFilter").IsEnabled=has && phone.Allowed;
        B("Verify").IsEnabled=has && phone.Allowed;
        Find<CheckBox>("Graceful").IsEnabled=ios18 && driver && connected;
        B("Alt").IsEnabled=streaming?!stopping:!busy && prepared && (ios18?phone.Screenshots:phone.Display);
        var mark=TrustRun;
        B("RecordTrust").Visibility=mark==null?Visibility.Collapsed:Visibility.Visible;
        B("RecordTrust").IsEnabled=mark!=null && !mark.PromptRecorded;
        if(mark!=null && mark.PromptRecorded)Label("RecordTrust","Prompt recorded","已记录信任弹窗");
        else Label("RecordTrust","Mark trust prompt now","出现信任弹窗，点此记录");
        bool setupB=prepared && phone.Is27 && phone.Filter=="absent";
        B("ParentTrial").Visibility=prepared && !streaming && (driver || phone.Is27)?Visibility.Visible:Visibility.Collapsed;
        B("ParentTrial").IsEnabled=(driver || setupB) && prepared && !busy && !restart;
        if(setupB)Label("ParentTrial","B   ·   Set up filter for Mirract-style test","B   ·   准备 Mirract 参考方案的父驱动");
        else if(!driver)Label("ParentTrial","B   ·   Check filter in Manage","B   ·   请在设备管理中检查父驱动");
        else Label("ParentTrial","B   ·   Mirract-style USB (experimental)","B   ·   Mirract 参考方案（实验）");
        B("Pad").IsEnabled=!busy && prepared;
        Label("Pad","Touch pad","仅触控板");
        if(has && phone.Is27){
            Text("DriverTitle",L("iOS 27  ·  B only","iOS 27  ·  仅 B 方案需要"));
            Text("DriverDetail",L("A uses native video without a filter. B needs only the parent filter. No MI_02 binding.","A 使用原生画面，无需过滤驱动。B 只需父设备过滤驱动，不绑定 MI_02。"));
        }else{
            Text("DriverTitle",L("iOS 18  ·  QuickTime USB","iOS 18  ·  QuickTime USB"));
            Text("DriverDetail",L("Both use a filter. Only A needs independent video. Remove the video binding before the filter.","两种方案都需要父驱动，仅 A 需独立视频。撤销时先撤销视频绑定。"));
        }
        if(streaming)Label("Alt","Retry touch","重试触控");
        else if(has && phone.Is27)Label("Alt","Try GPU","尝试硬解");
        else Label("Alt","Compatibility","兼容投屏");
        Find<ProgressBar>("Progress").IsIndeterminate=busy && (!streaming || stopping || metrics=="");
        B("Start").IsEnabled=!busy || (streaming && !stopping);
        Text("Metrics",streaming?metrics+fps:"");
        if(restart){
            B("Start").IsEnabled=B("Manage").IsEnabled=B("Refresh").IsEnabled=false;
            B("Alt").IsEnabled=B("Pad").IsEnabled=false;
            Header(L("Restart Windows","请重启 Windows"),L("Save your work. After restarting, reconnect the same phone and open AgentMobile to continue.","保存电脑上的工作。重启后接回原手机，打开 AgentMobile 继续。"),L("Restart required","等待重启"));
            return;
        }
        string refresh=L("Check again","重新检查");
        if(streaming){
            Header(stopping?L("Disconnecting","正在断开"):L("Mirroring session","投屏会话"),
                   stopping?L("Keep the cable connected until USB recovers.","正在释放设备，请等待 USB 恢复后再拔线。"):
                   L("Click or drag inside the preview. Close it to end the session.","在预览窗口中点击或按住拖动。关闭预览即可结束会话。"),
                   stopping?L("Finishing…","正在结束…"):L("End session","结束会话"));
            return;
        }
        if(observing!=null){
            Text("Signal",L("Checks paused","自动检查已暂停"));
            Header(L("B ended","B 方案已结束"),
                   L("If a trust prompt appears, mark it below. Refresh when ready to check the connection.",
                     "如果手机弹出信任提示，请点下方按钮记录。准备继续时再刷新设备。"),
                   L("Refresh device","刷新设备"));
            return;
        }
        switch(Next) {
            case "pair":Header(L("Trust this PC","信任这台电脑"),L("Unlock the iPhone. Confirm the request on your phone.","解锁 iPhone，发起请求后在手机上确认。"),L("Request trust","发起信任请求"));break;
            case "unlock":Header(L("Check your iPhone","请查看 iPhone"),L("Unlock the phone and respond to any prompt, then refresh.","请解锁手机并处理提示，随后刷新。"),refresh);break;
            case "unsupported":Header(L("Unsupported version","当前版本暂不支持"),L("Connect an iPhone with iOS 18 or 27.","请连接运行 iOS 18 或 27 的 iPhone。"),refresh);break;
            case "reveal":Header(L("Enable Developer Mode","开启开发者模式"),L("Open Settings → Privacy & Security on the iPhone. Enable Developer Mode, then restart and confirm.","在手机的「设置 → 隐私与安全性」中开启开发者模式，重启后确认。"),L("Show option on iPhone","在手机上显示开关"));break;
            case "mount":Header(L("Prepare touch control","准备触控服务"),L("Install the developer image from a local folder or confirm a download.","从本地目录挂载开发者镜像，或确认后下载。已有镜像会保留。"),L("Set up developer image","准备开发者镜像"));break;
            case "filter":Header(L("Set up fast mirroring","准备流畅投屏"),L("QuickTime needs a USB filter. Compatibility mode uses screenshots without changing drivers.","QuickTime 需要准备 USB 驱动。也可直接使用兼容投屏，无需改动驱动。"),L("Set up USB","配置 USB 驱动"));break;
            case "bind":Header(L("Prepare video interface","准备独立视频接口"),L("Bind Windows WinUSB to the video interface. Keep sync and other previews closed.","A 需要为独立视频配置 WinUSB，也可先试下方的 B 方案。"),L("Set up video","配置独立视频"));break;
            case "pad":Header(L("Touch control ready","触控已就绪"),L("No display service was detected. You can still use the touch pad.","未找到画面服务，可先用触控板操作手机。"),L("Open touch pad","打开触控板"));break;
            case "display":case "quicktime":case "compat":
                Header(L("Ready to mirror","准备就绪"),Next=="quicktime"?L("QuickTime video and touch. Pause sync before starting. USB will reconnect briefly.","独立视频与触控已选定。请先暂停同步，开始和结束时 USB 会短暂重连。"):
                    Next=="display"?L("Using the native display stream with CPU decoding. The camera pauses during mirroring.","使用原生视频流和 CPU 解码。投屏期间手机相机会暂停。"):
                    L("Using screenshots. Refresh rate varies. Check USB in Manage.","使用连续截图，刷新率有限。可在设备管理中检查驱动。"),
                    Next=="compat"?L("Start mirroring","开始投屏"):L("A   ·   AgentMobile","A   ·   AgentMobile 自有方案"));break;
            default:
                if(has)Header(L("Check connection","检查连接"),L("Keep your iPhone unlocked. Check Developer Mode and the developer image.","请保持解锁，检查开发者模式和镜像状态。"),refresh);
                else Header(L("Connect your iPhone","连接你的 iPhone"),empty.Length>0?empty:
                    L("Use a USB data cable and unlock one iPhone. Apple Devices must be installed on this PC.","用数据线连接一部已解锁的 iPhone。电脑需已安装 Apple Devices。"),L("Detect iPhone","检测设备"));
                break;
        }
    }
}
