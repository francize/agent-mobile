using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

[assembly:System.Reflection.AssemblyTitle("AgentMobile")]
[assembly:System.Reflection.AssemblyVersion("0.11.2.0")]

internal sealed partial class Desktop {
    [STAThread]
    static int Main(string[] args) {
        bool test=args.Length==1 && args[0]=="--self-test";
        try {
            if(args.Length==3 && args[0]=="--driver")return Setup.DriverJob(args[1],args[2]);
            if(!test && args.Length!=0)return 2;
            bool first;
            using(var instance=new Mutex(true,@"Local\AgentMobileWindowsUSB",out first)){
                if(!first){MessageBox.Show(L("AgentMobile is already open.","AgentMobile 已经打开。"),"AgentMobile");return 1;}
                var app=new Application();
                if(test)return SelfTest(app);
                var shell=new Desktop();
                shell.w.ContentRendered+=delegate {if(shell.generation==0)shell.Execute("refresh");};
                return app.Run(shell.w);
            }
        }catch(Exception e){
            if(test)File.WriteAllText("SelfTestError.txt",e.ToString());
            else MessageBox.Show(e.Message,"AgentMobile",MessageBoxButton.OK,MessageBoxImage.Error);
            return 1;
        }
    }

    static void Assert(bool ok,string name){if(!ok)throw new Exception(name);}
    void Snapshot(string name) {
        w.UpdateLayout();
        var screen=new RenderTargetBitmap((int)w.ActualWidth,(int)w.ActualHeight,96,96,PixelFormats.Pbgra32);
        screen.Render(w);
        var encoder=new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(screen));
        using(var f=File.Create(name+".png"))encoder.Save(f);
    }
    static int SelfTest(Application app) {
        string row="@phone|"+new string('a',64)+"|iPhone 12 Pro Max|18.7.8|Trusted|yes|yes|true|false|true|ready";
        var p=Phone.Parse(row);
        Assert(p.Next=="quicktime","iOS 18");
        p.Filter="absent";Assert(p.Next=="filter","filter");
        p.Filter="invalid";Assert(p.Next=="compat","fallback");
        p.Trust="Untrusted";Assert(p.Next=="pair","pair");
        p.Trust="Trusted";p.Touch=false;Assert(p.Next=="refresh","mounted without services");
        p.Image="no";Assert(p.Next=="mount","DDI");
        p.Developer="no";Assert(p.Next=="reveal","developer");
        p.Version="16.1";Assert(p.Next=="unsupported","unsupported");
        p=Phone.Parse(row);p.Version="27.3";p.Display=true;
        Assert(p.Next=="display","iOS 27");
        p.Display=false;Assert(p.Next=="pad","no display");
        Assert(Backend.Quote(@"C:\USB test\镜像\")=="\"C:\\USB test\\镜像\\.\"","folder quoting");
        Comparison.Folder=Path.Combine(Environment.CurrentDirectory,"comparison-fixture");
        Assert(Comparison.Fields.Split(',').Length==38,"sample shape");
        foreach(string ver in new[]{"18.7.8","27.3"}){
            foreach(bool b in new[]{false,true}){
                var fixture=Phone.Parse(row);fixture.Version=ver;
                var test=new Comparison(fixture,b?"parent":fixture.Is18?"quicktime":"display");
                test.Begin();
                test.Line("@phone|"+fixture.Key,null);
                test.Line("Error / private string C:\\hidden",null);
                test.Line("@sample|1,private",null);
                test.Line("@sample|"+String.Join(",",new string('1',38).ToCharArray()),null);
                test.Line("Touch ready / 触控已连接",null);
                test.Line("Touch / 触控: Locked private",null);
                if(b){
                    foreach(string signal in new[]{"@apple_probe_absent","@mux_parent","@mux_identified","@mux_pipes|1|132|3|512",
                        "@mux_claim|-22","@mux_clear|132|0","Rust USBMux FF/FE","@mux_first_in|20","@mux_version|2",
                        "@mux_write_error|20|-116","@mux_clear|private","Touch / 触控: DeviceGone lockdown: private",
                        "@restore_grace","@parent_idle","@mux_drain|2|2","@apple_retry","@mux_release|0","@mux_stopped","@restore_observe|3|0"})test.Line(signal,null);
                }
                test.End(new Result{Code=b?1:0});test.After(fixture,b);
                if(b){
                    test.ObservePrompt();test.ObservePrompt();
                    test.RefreshStarted();test.RefreshFinished(fixture);
                }
                Assert(!test.Failed && test.Completed,"trace persistence");
            }
        }
        var logs=Comparison.Files();
        Assert(logs.Length==4,"four comparison groups");
        Comparison.Annotate(logs[0],1,2,1);
        Comparison.Export("compare.csv");
        string csv=File.ReadAllText("compare.csv");
        Assert(csv.Contains("feedback,1/2/1") && csv.Contains("sample,") && csv.Contains("same_ready") &&
            csv.Contains("touch_failed,Locked") && csv.Contains("session_failed") && csv.Contains("rust_handshake") &&
            csv.Contains("mux_claim,-22") && csv.Contains("mux_pipes,1/132/3/512") && csv.Contains("mux_clear,132/0") &&
            csv.Contains("mux_version,2") && csv.Contains("mux_write_error,20/-116") && csv.Contains("mux_release,0") &&
            csv.Contains("mux_drain,2/2") && csv.Contains("parent_idle") && csv.Contains("scan_skipped") &&
            csv.Contains("manual_check,") && csv.Contains("manual_ready") &&
            csv.Split(new[]{"trust_prompt_mark"},StringSplitOptions.None).Length==3 &&
            csv.Contains("touch_stage,lockdown") && csv.Contains("restore_observe,3/0") && csv.Contains("apple_retry") &&
            csv.Contains("independent_17") && csv.Contains("display_cpu") && csv.Contains("parent_graceful") &&
            !csv.Contains("private") && !csv.Contains("hidden") && !csv.Contains(new string('a',64)),"export privacy and events");
        int ticks=0;
        app.ShutdownMode=ShutdownMode.OnExplicitShutdown;
        foreach(bool zh in new[]{true,false}){
            Chinese=zh;
            var shell=new Desktop();
            shell.w.Show();
            shell.SetPhone("@count|2");shell.Render();
            Assert(shell.phone==null && !shell.B("Bind").IsEnabled,"multiple phones");
            shell.SetPhone(row);shell.Render();
            string locale=zh?"zh":"en";
            Assert(shell.B("ParentTrial").IsEnabled && shell.Next=="quicktime","parent opt-in and independent default");
            shell.Snapshot(locale+"-ready");
            shell.Reports(true);shell.ListRuns(logs);shell.Snapshot(locale+"-compare");shell.Reports(false);
            shell.Tools(true);shell.Snapshot(locale+"-tools");shell.Tools(false);
            shell.SetPhone(row.Replace("18.7.8","27.3").Replace("true|false|true","true|true|true"));shell.Render();
            Assert(shell.B("ParentTrial").IsEnabled && shell.Next=="display","iOS 27 independent comparison choice");
            shell.phone.Filter="absent";shell.Render();
            Assert(shell.B("ParentTrial").IsEnabled && !shell.B("Bind").IsEnabled && shell.Next=="display","B setup does not change A");
            shell.phone.Filter="ready";shell.Render();
            shell.Snapshot(locale+"-display");
            shell.observing=new Comparison(shell.phone,"parent");
            shell.SetPhone("");shell.Render();
            Assert(shell.Next=="refresh" && shell.B("RecordTrust").IsVisible &&
                   shell.B("Start").IsEnabled && !shell.B("ParentTrial").IsEnabled,"B waits for manual refresh");
            shell.Snapshot(locale+"-after-b");
            shell.observing=null;
            shell.SetPhone(row);
            shell.restart=true;shell.Render();
            Assert(!shell.B("Start").IsEnabled && !shell.B("Manage").IsEnabled,"restart pending");
            shell.restart=false;
            shell.Find<System.Windows.Controls.CheckBox>("Graceful").IsChecked=true;
            shell.needsVideo=true;
            shell.Render();
            Assert(shell.Next=="bind" && shell.B("ParentTrial").IsEnabled,"parent without MI_02");
            shell.Snapshot(locale+"-parent");
            shell.SetPhone(row.Replace(new string('a',64),new string('b',64)));
            Assert(shell.Next=="quicktime","do not reuse binding state");
            Assert(shell.Find<System.Windows.Controls.CheckBox>("Graceful").IsChecked==false,"reset USB experiment");
            shell.streaming=true;shell.busy=true;shell.Render();
            Assert(!shell.B("Manage").IsEnabled && shell.B("Start").IsEnabled,"stop visible");
            shell.Event("1296x2784 · 1649 frames / 帧 · decode / 解码 8.60 ms");
            shell.Event("QuickTime · 6240 · capture / 采集 59.6 fps");
            Assert(shell.metrics.Contains("8.60") && shell.fps.Contains("59.6"),"metrics");
            var frame=new DispatcherFrame();
            var pulse=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(25)};
            pulse.Tick+=delegate {ticks++;};
            pulse.Start();
#if FIXTURE
            var simulated=new Backend();
            int before=ticks;
            var task=Task.Run(()=>simulated.Run("simulation",8,null,ready=>{
                shell.w.Dispatcher.BeginInvoke(new Action(delegate{
                    if(ready)simulated.Send("retry");
                    simulated.Send("stop");
                }));
            }));
#else
            var task=Task.Delay(500);
#endif
            task.ContinueWith(t=>shell.w.Dispatcher.BeginInvoke(new Action(()=>frame.Continue=false)));
            Dispatcher.PushFrame(frame);pulse.Stop();
#if FIXTURE
            Assert(task.Result.Code==0 && task.Result.Record=="@count|0" && ticks-before>=3,"worker and stop");
#endif
            shell.busy=false;shell.w.Close();
        }
        Assert(ticks>=4,"Dispatcher stalled");
        File.WriteAllText("Smoke.txt","PASS · A/B CSV, privacy, routes, setup guards, localization, metrics, WPF layout and dispatcher ticks "+ticks);
        return 0;
    }
}
