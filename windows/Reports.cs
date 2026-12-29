using System;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;

internal sealed partial class Desktop {
    Comparison trial;
    string[] runs=new string[0];
    void SetupComparison(){
        Label("Compare","A/B logs","对比日志");
        Label("Done","Back","返回");
        Label("Clear","Clear logs","清空日志");
        Label("Export","Export all · CSV","导出全部 CSV");
        Label("Feedback","Save feedback","保存标注");
        Text("CompareTitle",L("A/B comparison","投屏对比日志"));
        Text("CompareInfo",L("Test A and B on each phone. Use the same screen and window size. Tap, drag, idle for a minute and drag again. Close and reopen each route.",
            "同一部手机分别测 A、B，保持相同页面和窗口大小。点击、连续滑动，静置一分钟后再滑动。关闭预览，等待恢复，再用同一方案重进。"));
        Text("CompareNote",L("Last 60 runs stored locally. Includes model, iOS, timing, input counts and USB recovery. No IDs, coordinates, images or uploads. Attempts include failures.",
            "本地保留最近 60 次尝试，含失败记录。记录机型、系统、耗时、触控计数和 USB 恢复，不记录设备标识、坐标或画面，不自动上传。"));
        Text("FeedbackLabel",L("Optional observations · most recent first","实测标注（可选，最近一轮在前）"));
        Find<ComboBox>("Feel").ItemsSource=Chinese?new[]{"触控 · 未记录","触控 · 跟手","触控 · 有延迟","触控 · 不可用"}:new[]{"Touch · unknown","Responsive","Delayed","Unavailable"};
        Find<ComboBox>("Prompt").ItemsSource=Chinese?new[]{"信任 · 未记录","没有弹信任","弹出信任"}:new[]{"Trust · unknown","No prompt","Prompt appeared"};
        Find<ComboBox>("Again").ItemsSource=Chinese?new[]{"重进 · 未记录","重进正常","重进异常"}:new[]{"Reopen · unknown","Reopen OK","Reopen failed"};
        Find<ComboBox>("Runs").SelectionChanged+=delegate{
            foreach(string key in new[]{"Feel","Prompt","Again"})Find<ComboBox>(key).SelectedIndex=0;
            Text("ReportStatus","");
        };
        B("Compare").Click+=delegate{ShowReports();};
        B("Done").Click+=delegate{Reports(false);};
        B("Export").Click+=async delegate{await ReportAction("export");};
        B("Clear").Click+=async delegate{await ReportAction("clear");};
        B("Feedback").Click+=async delegate{await ReportAction("save");};
    }
    void Reports(bool show){
        ++generation;
        Find<Grid>("HomePanel").Visibility=show?Visibility.Collapsed:Visibility.Visible;
        Find<Border>("ComparePanel").Visibility=show?Visibility.Visible:Visibility.Collapsed;
    }
    void ListRuns(string[] files){
        runs=files;
        var menu=Find<ComboBox>("Runs");
        menu.ItemsSource=files.Select(f=>Path.GetFileNameWithoutExtension(f).Replace('_',' ')).ToArray();
        menu.SelectedIndex=files.Length==0?-1:0;
        foreach(string key in new[]{"Feel","Prompt","Again"})Find<ComboBox>(key).SelectedIndex=0;
        B("Clear").IsEnabled=B("Export").IsEnabled=B("Feedback").IsEnabled=files.Length>0;
        string count=String.Join("        ",new[]{"18","27"}.Select(os=>"iOS "+os+"    A × "+files.Count(f=>Path.GetFileName(f).Contains("_iOS"+os+"_A_") && !f.Contains("_A_alt_"))+"    B × "+files.Count(f=>Path.GetFileName(f).Contains("_iOS"+os+"_B_"))));
        Text("CompareCount",count);
        Text("ReportStatus",files.Length==0?L("Run A or B to start recording.","开始 A 或 B 投屏后自动记录。"):L("Export includes all attempts. File times are UTC.","导出包含所有尝试。列表时间为 UTC。"));
    }
    async void ShowReports(){
        if(busy)return;
        Reports(true);
        try{await ReportAction("load");}catch(Exception){Reports(false);}
    }
    async Task ReportAction(string action){
        var panel=Find<Border>("ComparePanel");
        if(!panel.IsEnabled)return;
        panel.IsEnabled=false;
        try{
            if(action=="load"){ListRuns(await Task.Run(()=>Comparison.Files()));return;}
            if(action=="clear"){
                if(!Confirm("Delete stored comparison logs? Exported copies are unaffected.","清空本地对比日志？已导出的文件会保留。"))return;
                var files=runs;
                await Task.Run(()=>{foreach(var file in files)File.Delete(file);});
                ListRuns(new string[0]);return;
            }
            if(action=="save"){
                int i=Find<ComboBox>("Runs").SelectedIndex;
                if(i<0)return;
                int feel=Find<ComboBox>("Feel").SelectedIndex,prompt=Find<ComboBox>("Prompt").SelectedIndex,again=Find<ComboBox>("Again").SelectedIndex;
                await Task.Run(()=>Comparison.Annotate(runs[i],feel,prompt,again));
                Text("ReportStatus",L("Saved. The last annotation wins.","已保存，分析时以该轮最后一次标注为准。"));return;
            }
            var save=new Microsoft.Win32.SaveFileDialog{FileName="AgentMobile-AB-"+DateTime.Now.ToString("yyyyMMdd-HHmmss")+".csv",DefaultExt=".csv",Filter="CSV|*.csv"};
            if(save.ShowDialog(w)!=true)return;
            string path=save.FileName;
            await Task.Run(()=>Comparison.Export(path));
            Text("ReportStatus",L("Exported to ","已导出到 ")+path);
        }catch(Exception){
            Text("ReportStatus",L("Could not read or save the logs. Check the folder and available space.","读写日志失败，请检查目录权限和磁盘空间。"));
        }finally{panel.IsEnabled=true;}
    }
}
