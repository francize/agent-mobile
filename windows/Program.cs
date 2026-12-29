using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

[assembly:System.Reflection.AssemblyTitle("AgentMobile")]
[assembly:System.Reflection.AssemblyVersion("0.10.0.0")]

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
            shell.Tools(true);shell.Snapshot(locale+"-tools");shell.Tools(false);
            shell.SetPhone(row.Replace("18.7.8","27.3").Replace("true|false|true","true|true|true"));shell.Render();
            Assert(!shell.B("ParentTrial").IsEnabled,"no parent on iOS 27");
            shell.Snapshot(locale+"-display");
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
        File.WriteAllText("Smoke.txt","PASS · routes, setup guards, localization, metrics, WPF layout and dispatcher ticks "+ticks);
        return 0;
    }
}
