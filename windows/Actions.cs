using System;
using System.IO;
using System.Threading.Tasks;
using System.Windows;
using System.Text.RegularExpressions;
using System.Windows.Controls;

internal sealed partial class Desktop {
    bool Confirm(string en,string zh) {
        return MessageBox.Show(w,L(en,zh),"AgentMobile",MessageBoxButton.OKCancel,MessageBoxImage.Question,MessageBoxResult.Cancel)==MessageBoxResult.OK;
    }
    void SetPhone(string record) {
        Phone next=record.StartsWith("@phone|")?Phone.Parse(record):null;
        string key=next!=null?next.Key:record.StartsWith("@count|")?record.Substring(7):"";
        if(key!=lastKey){
            needsVideo=false;
            Find<CheckBox>("Graceful").IsChecked=false;
        }
        lastKey=key;phone=next;
        empty=next!=null || key=="0"?"":key.Length>0?
            L("Disconnect other iPhones. Only one USB phone can be used at a time.","检测到多部手机，请只保留一部 iPhone。"):
            L("Check Apple Devices, unlock your iPhone and reconnect USB.","请检查 Apple Devices，解锁手机后重新连接数据线。");
    }
    async void Poll() {
        if(observing!=null || busy || polling || closing || Find<Border>("ComparePanel").IsVisible || Find<Border>("ToolsPanel").IsVisible)return;
        polling=true;
        int token=generation;
        try {
            var r=await Task.Run(()=>new Backend().Run("list",9));
            if(!closing && !busy && !Find<Border>("ComparePanel").IsVisible && token==generation && r.Record!="@list|"+lastKey &&
               (r.Record!="" || lastKey!=""))Execute("refresh");
        } catch { /* Start-up and manual refresh report missing files. */ }
        finally{polling=false;}
    }
    async Task Scan() {
        var r=await Task.Run(()=>new Backend().Run("scan",65));
        SetPhone(r.Record);
        if(r.Code!=0 || lastKey.Length==0)throw new InvalidOperationException(empty);
        if(phone!=null && phone.Next=="quicktime" && !needsVideo)
            needsVideo=await Task.Run(()=>Setup.VideoSetupNeeded());
    }
    void Stop() {
        if(stopping)return;
        stopping=true;
        if(active!=null)active.Send("stop");
        Status(L("Closing the preview and releasing USB…","正在关闭预览并释放 USB…"));Render();
    }
    void Event(string line) {
        if(line.StartsWith("Parent video") || line.StartsWith("Apple USBMux ready") || line.StartsWith("Rust USBMux")){
            Status(line);
            if(line.StartsWith("Rust USBMux FF/FE"))route=L("Parent + Rust USBMux","父驱动 + Rust USBMux");
            if(line.StartsWith("Apple USBMux ready"))route=L("Parent + Apple USBMux","父驱动 + Apple USBMux");
            Render();
        }
        else if(line=="@apple_retry"){
            route=L("Parent + Apple retry","父驱动 + 重试 Apple");
            Status(L("Retrying touch via Apple USB…","正在通过苹果服务重试触控…"));Render();
        }
        else if(line.StartsWith("Touch ready"))Status(L("Touch connected. Drag to scroll.","触控已连接，按住鼠标拖动可滚动。"));
        else if(line.StartsWith("View only"))Status(L("View only. Unlock the phone and retry touch.","当前仅预览，请解锁手机并重试触控。"));
        else if(line.StartsWith("Restoring USB")){stopping=true;Status(L("Restoring USB. Keep the phone connected.","正在恢复 USB，请保持连接。"));Render();}
        else if(line.StartsWith("USB mode request"))Status(L("Switching USB. Keep the phone unlocked.","正在切换 USB，请保持手机解锁。"));
        else if(line.StartsWith("Video path WinUSB"))Status(L("Independent USB video connected.","独立视频接口已连接。"));
        else if(line.StartsWith("Video ready"))Status(L("First frame received. Connecting touch…","首帧已收到，正在连接触控…"));
        else if(line.StartsWith("Release count") || line.StartsWith("Natural USB restore"))Status(line);
        else if(line.StartsWith("Cycle original"))Status(L("Reconnecting the original phone…","正在重新连接原手机…"));
        else if(line.StartsWith("Apple USB responsive"))Status(L("Apple USB restored.","苹果 USB 通信已恢复。"));
        else if(line.StartsWith("Download /") || line.StartsWith("Mounting /"))Status(line);
        else if(streaming && !stopping){
            var size=Regex.Match(line,@"^(\d+x\d+) .*?([\d.]+) ms$");
            var rate=Regex.Match(line,@"([\d.]+) fps");
            if(size.Success)metrics=size.Groups[1].Value+L("   ·   decode ","   ·   解码 ")+size.Groups[2].Value+" ms";
            if(rate.Success)fps=L("   ·   capture ","   ·   采集 ")+rate.Groups[1].Value+" fps";
            Text("Metrics",metrics+fps);
            Find<ProgressBar>("Progress").IsIndeterminate=false;
        }
    }
    async Task<Result> Job(string args,int seconds,Action<bool> hold=null) {
        var backend=new Backend{Trial=trial};
        active=backend;
        Action<string> events=delegate(string line){
            w.Dispatcher.BeginInvoke(new Action(delegate{if(active==backend && !closing)Event(line);}));
        };
        try{return await Task.Run(()=>backend.Run(args,seconds,events,hold));}
        finally{active=null;}
    }
    static void Check(Result r) {
        if(r.Offline)throw new InvalidOperationException(L("Apple USB did not respond. Reconnect this iPhone and refresh.","苹果服务未响应，请重新插拔原手机后刷新。"));
        if(r.Code!=0)throw new InvalidOperationException(r.Error==""?L("USB job failed. Reconnect and refresh.","设备操作未完成，请重新连接后刷新。"):r.Error);
    }
    string DriverResult(int code) {
        if(code==3010)restart=true;
        if(code==3010)return L("Save your work and restart Windows. Open the app and verify the driver.","请保存工作后重启 Windows，重新打开应用验证驱动。");
        if(code!=0)throw new InvalidOperationException(L("Setup did not complete. Verify before retrying.","配置未完成，请先检查驱动状态。"));
        return L("Request completed. Refresh to verify after reconnection.","操作完成，重新连接后请刷新核验。");
    }
    async Task<string> VideoSetup(bool remove) {
        if(!Confirm(remove?"Remove only this app’s WinUSB binding on this phone? Pause sync. USB will reconnect.":
                "Pause sync and close other previews. Check the video interface and request administrator permission if a binding is needed. USB will reconnect.",
                remove?"仅撤销本应用对原手机视频接口的绑定？请暂停同步，USB 将重连。":
                "请暂停同步并关闭其他预览。将切换 USB 并检查独立视频接口，需要绑定时再请求管理员权限。USB 将重连。"))return "";
        Status(L("Preparing the video interface…","正在准备视频接口…"));
        var target=phone;
        int result=-1;Exception failure=null;
        var job=await Job("hold "+target.Key,360,delegate(bool bound){
            try{
                if(bound && !remove)result=0;
                else result=Backend.Elevate(remove?"unbind":"bind",target);
            }catch(Exception e){failure=e;}
            finally{active.Send("stop");}
        });
        if(failure!=null)throw failure;
        if(result==3010)return DriverResult(result);
        Check(job);
        if(result==0)needsVideo=remove;
        return DriverResult(result);
    }
    async Task<string> Image(string action) {
        bool download=action=="download";
        string source="download";
        if(!download) {
            var candidates=new[]{Backend.Dir,Path.Combine(Backend.Dir,phone.Is18?"AgentMobile-DDI-27C47":"Xcode_iOS_DDI_Cryptex"),
                Path.Combine(Backend.Dir,phone.Is18?"Xcode_iOS_DDI_Personalized":"DDI-27"),
                Path.GetFullPath(Path.Combine(Backend.Dir,"..",phone.Is18?"AgentMobile-DDI-27C47":"Xcode_iOS_DDI_Cryptex"))};
            string dir=null;
            if(action=="mount")dir=await Task.Run(()=>Array.Find(candidates,x=>File.Exists(Path.Combine(x,"BuildManifest.plist"))));
            if(dir==null){
                if(action=="mount"){Tools(true);return "";}
                var dialog=new Microsoft.Win32.OpenFileDialog {Title=L("Select BuildManifest.plist inside the DDI folder","请在镜像目录中选择 BuildManifest.plist"),
                    Filter="BuildManifest.plist|BuildManifest.plist",CheckFileExists=true};
                if(dialog.ShowDialog(w)!=true)return "";
                dir=Path.GetDirectoryName(dialog.FileName);
            }
            source="local "+Backend.Quote(dir);
            if(!Confirm("Verify and mount this developer image?\n"+dir+(phone.Is27?"\nSend a device signing request to Apple.":"\nOffline. Use the phone’s cached ticket only."),
                "校验并挂载此开发者镜像？\n"+dir+(phone.Is27?"\n将向苹果提交设备签名请求。":"\n完全离线，仅使用手机已有签名。")))return "";
        } else if(!Confirm("Download about 20 MB from github.com/doronz88/DeveloperDiskImage and mount the verified files? "+(phone.Is27?"Send a device signing request to Apple.":"No Apple request without separate approval."),
            "从 github.com/doronz88/DeveloperDiskImage 下载约 20 MB 并在校验后挂载？"+(phone.Is27?"将向苹果提交设备签名请求。":"向苹果申请签名需要单独确认。")))return "";
        string prefix="mount "+phone.Key+(phone.Is27?" 27 ":" 18 ");
        Status(L("Verifying the developer image…","正在检查开发者镜像…"));
        var r=await Job(prefix+(phone.Is27?"apple ":"offline ")+source,490);
        if(phone.Is18 && r.NoTicket && !closing){
            if(!Confirm("No cached ticket. Allow a device signing request to Apple?"+(download?" The image will be downloaded again.":""),
                "没有可用的缓存签名。允许向苹果提交设备签名请求？"+(download?"将重新下载镜像。":"")))return L("Signing cancelled.","已取消签名。");
            r=await Job(prefix+"apple "+source,490);
        }
        Check(r);
        return L("Touch services verified.","已确认触控服务可用。");
    }
    async Task<string> Perform(string action) {
        switch(action) {
            case "refresh":case "unlock":case "unsupported":return "";
            case "pair":
                if(!Confirm("Request access to this iPhone? Confirm on your phone.","向此 iPhone 请求信任？请在手机上确认是否允许电脑访问。"))return "";
                Status(L("Confirm trust on your phone…","请在手机上确认信任…"));
                Check(await Job("pair "+phone.Key,90));return L("Trusted.","信任已确认。");
            case "reveal":
                Check(await Job("reveal "+phone.Key,90));return L("On the phone, enable Developer Mode in Privacy & Security.","请在手机的「隐私与安全性」中手动开启开发者模式。");
            case "mount":case "local":case "download":return await Image(action);
            case "verify":
                await Task.Run(()=>Setup.VerifyDesktop());return L("USB filter verified.","USB 过滤驱动已通过验证。");
            case "filter":case "rollback":
                bool install=action=="filter";
                if(!Confirm(install?"Install the signed libusb0 system driver and attach the filter to this iPhone only? Pause sync. USB will reconnect and Windows may require a restart.":
                    "Remove this phone’s filter? Detach the second phone first. Removing the last binding removes the app’s service. Pause sync. USB may disconnect.",
                    install?"安装签名的 libusb0 系统驱动并仅为当前手机绑定过滤器？请先暂停同步。USB 将重连，可能需要重启 Windows。":
                    "撤销此手机过滤驱动及本工具创建的系统服务？请先撤销独立视频绑定，暂停同步。USB 可能断开。"))return "";
                Status(L("Check the Windows administrator prompt…","请核对 Windows 管理员权限提示…"));
                int rc=await Task.Run(()=>Backend.Elevate(install && phone.Is27?"filter27":action,phone));
                if(rc==0 && install && phone.Is18)needsVideo=true;
                return DriverResult(rc);
            case "bind":case "unbind":return await VideoSetup(action=="unbind");
        }
        if(action=="parent" && !Confirm("Pause sync. USB will reconnect. Try parent video without using or changing the MI_02 driver? If Apple communication fails, try Rust USBMux for this trusted phone. Refresh manually after closing.",
            "请先暂停同步。B 通过父驱动传输视频，不更改 MI_02 驱动。USB 将重连，苹果通信失效时会尝试 Rust USBMux，退出后暂停自动检查，请手动刷新。继续吗？"))return "";
        streaming=true;stopping=false;metrics=fps="";
        route=action=="parent"?L("Parent filter","父驱动视频"):action=="quicktime"?"QuickTime USB":action=="pad"?L("Touch pad","触控板"):action=="compat"?L("Screenshots","连续截图"):
                action=="gpu"?"Display · GPU":"Display · CPU";
        Status(L("Starting ","正在启动 ")+route+"…");Render();
        if(action=="quicktime" && Find<CheckBox>("Graceful").IsChecked==true)
            action="quicktime-graceful";
        if(Comparison.Plan(phone,action)!=null)trial=new Comparison(phone,action);
        Render();
        var result=await Job(action+" "+phone.Key,1950);
        if(result.Offline)Check(result);
        if(result.ParentBlocked)return L("Check trust and unlock the original phone first.","请核对信任状态并解锁原手机。");
        if(result.ParentFailed)return L("Touch unavailable. Use route A.","备用反控未连接，请返回 A 方案。");
        if(result.NeedVideo) {
            needsVideo=true;
            return L("Video interface unavailable. Check video setup or use Compatibility.","独立视频接口不可用，请配置视频接口或使用兼容投屏。");
        }
        Check(result);
        return L("Session ended.","会话已结束。");
    }
    async void Execute(string action) {
        if(busy || closing)return;
        var manual=observing;
        observing=null;
        busy=true;trial=null;generation++;timer.Stop();Tools(false);Render();
        if(manual!=null)await Task.Run(()=>manual.RefreshStarted());
        string outcome="";
        try {
            Status(L("Checking device…","正在检查设备…"));
            outcome=await Perform(action);
        } catch(Exception e){outcome=e.Message;}
        bool scanned=false;
        try {
            streaming=false;stopping=false;
            if(trial!=null && trial.Parent){
                // Neither the immediate scan nor a timer tick may reopen
                // Lockdown while Windows is bringing back the Apple stack.
                observing=trial;
                SetPhone("");
            }
            Render();
            if(!closing && !Find<Border>("ToolsPanel").IsVisible){
                if(outcome.Length>0)Status(outcome);
                try {
                    if(!restart && observing==null){await Scan();scanned=true;}
                    if(outcome=="")Status(phone==null?empty.Length>0?empty:L("Waiting for an iPhone…","正在等待 iPhone…"):L("Device check complete.","设备检查完成。"));
                }catch(Exception e){SetPhone("");Status(outcome.Length>0?outcome+"  "+e.Message:e.Message);}
            }
            if(manual!=null){
                var checkedPhone=scanned?phone:null;
                await Task.Run(()=>manual.RefreshFinished(checkedPhone));
            }
            if(trial!=null){
                var t=trial;trial=null;
                var current=scanned?phone:null;
                bool skipped=closing || t.Parent;
                await Task.Run(()=>t.After(current,skipped));
                if(t.Failed)Status(L("Recording failed. Check local disk space.","对比日志写入失败，请检查本地磁盘空间。"));
            }
        } finally {
            busy=false;
            if(closing)w.Close();
            else {Render();if(!restart && observing==null)timer.Start();}
        }
    }
}
