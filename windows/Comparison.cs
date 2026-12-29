// Per-job numeric telemetry. The backend drains the pipes off the dispatcher.
// Never persist stdout/stderr, command lines, device keys or pointer positions.
using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

internal sealed class Comparison {
    internal static string Folder=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"AgentMobile","CompareV1");
    internal const string Fields="worker_us,interval_us,source_w,source_h,draw_w,draw_h,first_packet_us,first_decode_us,first_draw_us,packets,video_bytes,queue_full,frames_decoded"+
        ",decode_calls,decode_total_us,decode_p95_bound_us,decode_max_us,draws,draw_total_us,draw_p95_bound_us,draw_max_us"+
        ",gap_count,gap_total_us,gap_p95_bound_us,gap_max_us,gaps_gt50ms,draw_fail,mouse_down,mouse_move,mouse_up,hid_down,hid_move,hid_up,hid_fail,hid_calls,hid_total_us,hid_p95_bound_us,hid_max_us";
    internal const string Header="run,start_utc,app,windows,logical_cpus,model,ios,group,plan,filter,trust,developer,ddi,touch_service,display_service,elapsed_ms,event,value,worker_cpu_ms,worker_rss_bytes,"+Fields;
    static readonly int Count=Fields.Split(',').Length;
    static readonly CultureInfo Inv=CultureInfo.InvariantCulture;
    static readonly string Blank=new string(',',Count-1);
    readonly Stopwatch clock=new Stopwatch();
    readonly string prefix,name;
    readonly Phone original;
    readonly object writeLock=new object();
    internal readonly bool Parent;
    internal bool PromptRecorded;
    internal bool Failed;
    internal bool Completed;
    internal static string Plan(Phone p,string action) {
        if(p==null)return null;
        if(action=="quicktime" && p.Is18)return "A,independent_17";
        if(action=="quicktime-graceful" && p.Is18)return "A_alt,independent_17_graceful";
        if(action=="display" && p.Is27)return "A,display_cpu";
        if(action=="parent" && (p.Is18 || p.Is27))return "B,parent_graceful";
        return null;
    }
    static string Safe(string s,string pattern){
        return Regex.IsMatch(s??"",@"\A(?:"+pattern+@")\z",RegexOptions.CultureInvariant)?s:"unknown";
    }
    internal Comparison(Phone phone,string action) {
        original=phone;
        Parent=action=="parent";
        var date=DateTime.UtcNow;
        var plan=Plan(phone,action);
        if(plan==null)throw new ArgumentException("Unexpected comparison route");
        name=date.ToString("yyyyMMdd-HHmmss-fff",Inv)+"_iOS"+(phone.Is18?"18":"27")+"_"+plan.Replace(',','_')+"_"+Guid.NewGuid().ToString("N").Substring(0,8);
        var model=Safe(phone.Model,@"iPhone(?:[0-9]{1,2},[0-9]{1,2}| [A-Za-z0-9 ()-]{1,32})").Replace(',','_');
        prefix=String.Join(",",name,date.ToString("yyyy-MM-ddTHH:mm:ss.fffZ",Inv),"0.11.2",Environment.OSVersion.Version.ToString(),
            Environment.ProcessorCount.ToString(Inv),model,Safe(phone.Version,@"[0-9]{1,2}(?:\.[0-9]{1,3}){1,3}"),plan,
            Safe(phone.Filter,"ready|absent|invalid|unknown|na"),Safe(phone.Trust,"Trusted|Untrusted|Denied|Locked|Pending"),
            Safe(phone.Developer,"yes|no"),Safe(phone.Image,"yes|no"),phone.Touch?"1":"0",phone.Display?"1":"0")+",";
    }
    static readonly Regex FileName=new Regex(@"\A[0-9]{8}-[0-9]{6}-[0-9]{3}_iOS(?:18|27)_[AB]_[a-z0-9_]+_[0-9a-f]{8}\.csv\z");
    internal static string[] Files(){
        if(!Directory.Exists(Folder))return new string[0];
        return Directory.GetFiles(Folder,"*.csv").Where(f=>FileName.IsMatch(Path.GetFileName(f)) && (File.GetAttributes(f)&FileAttributes.ReparsePoint)==0).OrderByDescending(f=>f,StringComparer.Ordinal).ToArray();
    }
    string PathName {get{return Path.Combine(Folder,name+".csv");}}
    internal void Begin(){
        clock.Start();
        try {
            Directory.CreateDirectory(Folder);
            using(var f=new FileStream(PathName,FileMode.CreateNew,FileAccess.Write,FileShare.Read)){}
            foreach(var old in Files().Skip(60))File.Delete(old);
            Mark("begin");
        } catch(Exception){Failed=true;}
    }
    void Mark(string kind,string value="",string sample=null,Process process=null) {
        if(Failed)return;
        long ms=clock.ElapsedMilliseconds;
        string cpu="",rss="";
        if(process!=null)try{
            process.Refresh();
            cpu=((long)process.TotalProcessorTime.TotalMilliseconds).ToString(Inv);
            rss=process.WorkingSet64.ToString(Inv);
        }catch(InvalidOperationException){}catch(System.ComponentModel.Win32Exception){}catch(NotSupportedException){}
        var bytes=Encoding.ASCII.GetBytes(prefix+ms.ToString(Inv)+","+kind+","+value+","+cpu+","+rss+","+(sample??Blank)+"\r\n");
        lock(writeLock){
            try{
                // Never recreate a run if it was cleared during observation.
                using(var stream=new FileStream(PathName,FileMode.Open,FileAccess.Write,FileShare.Read)){
                    stream.Seek(0,SeekOrigin.End);
                    stream.Write(bytes,0,bytes.Length);
                }
            }catch(Exception){Failed=true;}
        }
    }

    static readonly string[,] Signals={
        {"@video_display","video_display"},{"@sampler_start","worker_ready"},{"@sampler_failed","sampler_failed"},{"@stop","stop_requested"},
        {"@decoder|cpu","decoder_cpu"},{"@touch_connect","touch_connect"},{"@touch_offline","touch_offline"},
        {"@apple_probe_absent","apple_probe_absent"},{"@apple_probe_timeout","apple_probe_timeout"},
        {"@apple_probe_socket","apple_probe_socket"},{"@apple_probe_bad_device","apple_probe_bad_device"},
        {"@mux_parent","mux_parent"},{"@mux_identified","mux_identified"},{"@mux_stopped","mux_stopped"},
        {"@restore_grace","restore_grace"},{"@parent_idle","parent_idle"},
        {"@restore_wait","restore_wait"},{"@restore_timeout","restore_timeout"},{"@apple_retry","apple_retry"},
        {"@touch_retry","touch_retry"},{"@touch_release|true","touch_released"},{"@touch_release|false","touch_release_timeout"},
        {"@preview_end","preview_end"},{"@parent-failed","parent_failed"},{"@parent-blocked","parent_blocked"},
        {"@video-unavailable","independent_missing"},{"@mux_exclusive","mux_exclusive_attempt"},{"@mux_open","mux_exclusive_ok"},
        {"Touch ready","touch_ready"},{"Touch timeout","touch_timeout"},{"View only","view_only"},
        {"Video path WinUSB","video_independent"},{"Parent video","video_parent"},{"Apple USBMux ready","apple_selected"},
        {"Rust USBMux starting","rust_attempt"},{"Rust USBMux FF/FE","rust_handshake"},{"Rust USBMux failed","rust_failed"},
        {"Apple USB before claim","apple_before_claim"},{"Apple USB during video","apple_during_video"},
        {"USB mode request","usb_mode"},{"Filter stable","filter_stable"},{"FF/2A ","video_descriptor"},
        {"Initialize pipes","init_pipes"},{"QuickTime USB data","qt_usb_data"},{"Video ready","qt_decoded"},
        {"H.264","qt_first_packet"},{"Handshake recovery","handshake_recovery"},{"Stream failed","stream_failed"},
        {"Capture ended","capture_failed"},{"Restoring USB","restore_begin"},{"Natural USB restore","restore_natural"},
        {"Original configuration selected","restore_auto"},{"USB configuration restored","restored"},
        {"Cycle original","cycle_attempt"},{"USB cycle","cycle_result"},{"USB replug","cycle_unconfirmed"},
        {"Checking Apple USB","apple_check"},{"Apple USB responsive","apple_restored"},{"Apple USB unavailable","apple_offline"},
        {"Decode /","decode_error"},{"Colour conversion","colour_error"},{"Preview ended","preview_error"},
        {"Preview stopped","preview_stopped"},{"Stop request","stop_failed"},{"Error /","worker_error"}
    };
    internal void Line(string line,Process process){
        if(Failed || String.IsNullOrEmpty(line) || line.Length>2048)return;
        if(line.StartsWith("@sample|",StringComparison.Ordinal)){
            string s=line.Substring(8);
            if(s.Split(',').Length==Count && Regex.IsMatch(s,@"\A[0-9]{1,19}(?:,[0-9]{1,19})*\z"))Mark("sample","",s,process);
            else Mark("bad_sample");
            return;
        }
        if(line.StartsWith("@usb_config|") || line.StartsWith("@release|") || line.StartsWith("@mux_claim|") ||
           line.StartsWith("@mux_pipes|") || line.StartsWith("@mux_clear|") || line.StartsWith("@mux_first_in|") ||
           line.StartsWith("@mux_read_error|") || line.StartsWith("@mux_write_error|") ||
           line.StartsWith("@mux_version|") || line.StartsWith("@mux_release|") || line.StartsWith("@mux_drain|") || line.StartsWith("@restore_observe|")){
            var parts=line.Split('|');
            if(parts.Skip(1).All(v=>Regex.IsMatch(v,@"\A-?[0-9]{1,6}\z")))
                Mark(parts[0].Substring(1),String.Join("/",parts.Skip(1)));
            return;
        }
        if(line.StartsWith("Touch /")){
            var reason=Regex.Match(line,@"^Touch / 触控: (DeveloperModeOff|DdiMissing|DdiOutdated|Untrusted|Locked|Busy|DeviceGone|Error)\b");
            Mark("touch_failed",reason.Success?reason.Groups[1].Value:"unknown");
            var stage=Regex.Match(line,@"^Touch / 触控: [A-Za-z]+ (lockdown|usbmuxd|pair record|tunnel|service list|touch|keyboard|clipboard):");
            if(stage.Success)Mark("touch_stage",stage.Groups[1].Value.Replace(' ','_'));
            if(line.Contains("device socket io failed"))Mark("touch_socket_error");
            return;
        }
        if(line.StartsWith("MI_01 driver")||line.StartsWith("MI_02 driver")){
            var code=Regex.Match(line,@"Some\(([0-9]{1,5})\)");
            Mark(line.Substring(0,5)+(line.Contains("WINUSB")?"_winusb":"_other"),code.Success?code.Groups[1].Value:"");
            return;
        }
        for(int i=0;i<Signals.GetLength(0);i++){
            if(!line.StartsWith(Signals[i,0],StringComparison.Ordinal))continue;
            string key=Signals[i,1],v="";
            if(key=="usb_mode")key=line.Contains("true")?"usb_enable":"usb_disable";
            if(key=="apple_before_claim" || key=="apple_during_video")v=line.EndsWith("true")?"1":"0";
            if(key=="cycle_result" || key=="usb_enable" || key=="usb_disable" || key=="filter_stable")
                v=Regex.Match(line,@"-?[0-9]{1,6}(?= ms$|$)").Value;
            if(key=="rust_failed" || key=="worker_error" || key=="stream_failed"){
                foreach(string token in new[]{"MI_01 busy","USBMux claim","USBMux magic","USBMux frame","USBMux TCP","USBMux acknowledgment","USBMux SYN","USBMux protocol","No FF/FE","USBMux read","USBMux write","USBMux VERSION","USBMux configuration","USBMux parent open","USBMux reader closed","first frame timeout","Developer Mode","Developer image","No display service","Device changed","Video claim failed","No video","Trust","locked","timeout","socket","0x800"})
                    if(line.IndexOf(token,StringComparison.OrdinalIgnoreCase)>=0){v=token.Replace(' ','_');break;}
            }
            Mark(key,v);return;
        }
    }
    internal void End(Result r){
        if(r.ParentFailed || r.ParentBlocked || r.Offline || r.NeedVideo || r.Code!=0)Mark("session_failed");
        Mark("exit",r.Code.ToString(Inv));Completed=true;
    }
    internal void Abort(bool timedOut){Mark(timedOut?"timeout":"worker_exception");}
    internal void ObservePrompt(){
        if(!Parent || PromptRecorded)return;
        PromptRecorded=true;
        Mark("trust_prompt_mark");
    }
    internal void RefreshStarted(){Mark("manual_check");}
    internal void RefreshFinished(Phone p){
        Mark(p==null?"manual_not_found":p.Key!=original.Key?"manual_changed":
            p.Ready?"manual_ready":p.Trusted?"manual_not_ready":"manual_check_trust");
    }
    internal void After(Phone p,bool skipped){
        Mark(skipped?"scan_skipped":p==null?"not_found":p.Key!=original.Key?"phone_changed":
            p.Ready?"same_ready":p.Trusted?"same_not_ready":"same_check_trust");
    }
    internal static void Annotate(string file,int control,int trust,int reenter){
        if(!Files().Contains(file) || control<0 || control>3 || trust<0 || trust>2 || reenter<0 || reenter>2)throw new InvalidDataException();
        var first=File.ReadLines(file).First().Split(',');
        File.AppendAllText(file,String.Join(",",first.Take(15))+",,feedback,"+control+"/"+trust+"/"+reenter+",,,"+Blank+"\r\n",Encoding.ASCII);
    }
    internal static void Export(string path){
        var files=Files();
        if(files.Length==0 || String.Equals(Path.GetDirectoryName(Path.GetFullPath(path)),Folder,StringComparison.OrdinalIgnoreCase))throw new InvalidDataException();
        using(var writer=new StreamWriter(path,false,new UTF8Encoding(true))){
            writer.WriteLine(Header);
            foreach(var file in files.Reverse()){
                foreach(var row in File.ReadLines(file)){
                    var fields=row.Split(',');
                    if(fields.Length!=Count+20 || fields[0]!=Path.GetFileNameWithoutExtension(file) ||
                        fields.Any(x=>!Regex.IsMatch(x,@"\A(?:[A-Za-z0-9][A-Za-z0-9._:/ ()-]*|-[0-9]+)?\z")))throw new InvalidDataException();
                    writer.WriteLine(row);
                }
            }
        }
    }
}
