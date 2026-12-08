//! Golden XML documents written by hand from the rules in `docs/spec/api.md` section 2.1
//! (tag names, plural to singular item names, `True`/`False`, empty elements for null, escaping
//! of `& < >` only) and the key order of sabnzbd's `build_history` / `build_status` /
//! `list_cats`. They are deliberately not derived from our own JSON output.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::Harness;

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n";

#[tokio::test]
async fn golden_get_cats() {
    let h = Harness::new();
    let r = h.api("mode=get_cats&output=xml").await;
    let want = format!(
        "{HEAD}<categories><category>*</category>\n<category>movies</category>\n\
         <category>tv</category>\n<category>audio</category>\n<category>software</category>\n\
         </categories>\n\n"
    );
    assert_eq!(r.body, want);
    let r = h.api("mode=get_scripts&output=xml").await;
    assert_eq!(
        r.body,
        format!(
            "{HEAD}<scripts><script>None</script>\n<script>Another.sh</script>\n\
             <script>notify.py</script>\n</scripts>\n\n"
        )
    );
}

#[tokio::test]
async fn golden_history() {
    let h = Harness::new();
    let r = h.api("mode=history&output=xml").await;
    // Slot layout of `fetch_history` + `unpack_history_info`; the first slot is the job still in
    // post-processing (`action_line`, `loaded`), the second the finished one from the database.
    let pp = "<slot><completed>1700000000</completed>\n<name>Unpacking.Release</name>\n\
        <nzb_name>Unpacking.Release</nzb_name>\n<category>*</category>\n<pp></pp>\n\
        <script></script>\n<report></report>\n<url></url>\n<status>Extracting</status>\n\
        <nzo_id>SABnzbd_nzo_pp000001</nzo_id>\n<storage></storage>\n<path></path>\n\
        <script_line></script_line>\n<download_time>0</download_time>\n\
        <postproc_time>0</postproc_time>\n\
        <stage_log><slot><name>Download</name>\n<actions><item>Downloaded in 1 second</item>\n\
        </actions>\n</slot>\n</stage_log>\n\
        <downloaded>0</downloaded>\n<fail_message></fail_message>\n<url_info></url_info>\n\
        <bytes>1048576</bytes>\n<md5sum></md5sum>\n<password></password>\n\
        <duplicate_key></duplicate_key>\n<archive>False</archive>\n<time_added>0</time_added>\n\
        <size>1.0 MB</size>\n<action_line>Unpacking 3/5</action_line>\n<loaded>True</loaded>\n\
        <retry>False</retry>\n</slot>\n";
    let done = "<slot><completed>1699999900</completed>\n<name>Finished.Release</name>\n\
        <nzb_name>Finished.Release</nzb_name>\n<category>movies</category>\n<pp></pp>\n\
        <script></script>\n<report></report>\n<url></url>\n<status>Completed</status>\n\
        <nzo_id>SABnzbd_nzo_done0001</nzo_id>\n<storage>/complete/Finished.Release</storage>\n\
        <path></path>\n<script_line></script_line>\n<download_time>0</download_time>\n\
        <postproc_time>0</postproc_time>\n\
        <stage_log><slot><name>Download</name>\n<actions><item>Downloaded in 5 seconds</item>\n\
        </actions>\n</slot>\n</stage_log>\n\
        <downloaded>3145728</downloaded>\n<fail_message></fail_message>\n<url_info></url_info>\n\
        <bytes>3145728</bytes>\n<md5sum></md5sum>\n<password></password>\n\
        <duplicate_key></duplicate_key>\n<archive>False</archive>\n<time_added>0</time_added>\n\
        <size>3.0 MB</size>\n<action_line></action_line>\n<loaded>False</loaded>\n\
        <retry>False</retry>\n</slot>\n";
    let want = format!(
        "{HEAD}<history><total_size>0</total_size>\n<month_size>0</month_size>\n\
         <week_size>0</week_size>\n<day_size>0</day_size>\n<slots>{pp}{done}</slots>\n\
         <ppslots>1</ppslots>\n<noofslots>2</noofslots>\n\
         <last_history_update>7</last_history_update>\n<version>4.5.0</version>\n</history>\n\n"
    );
    assert_eq!(r.body, want);
    // unchanged marker
    let r = h.api("mode=history&last_history_update=7&output=xml").await;
    assert_eq!(r.body, format!("{HEAD}<history>False</history>\n\n"));
}

#[tokio::test]
async fn golden_status() {
    let h = Harness::new();
    let r = h.api("mode=fullstatus&output=xml").await;
    let want = format!(
        "{HEAD}<status><version>4.5.0</version>\n<paused>False</paused>\n<pause_int>0</pause_int>\n\
         <paused_all>False</paused_all>\n<diskspace1>120.50</diskspace1>\n\
         <diskspace2>80.25</diskspace2>\n<diskspace1_norm>120.5 G</diskspace1_norm>\n\
         <diskspace2_norm>80.2 G</diskspace2_norm>\n<diskspacetotal1>500.00</diskspacetotal1>\n\
         <diskspacetotal2>250.00</diskspacetotal2>\n<speedlimit>50</speedlimit>\n\
         <speedlimit_abs>1048576</speedlimit_abs>\n<have_warnings>1</have_warnings>\n\
         <finishaction></finishaction>\n<quota>0 B</quota>\n<have_quota>False</have_quota>\n\
         <left_quota>0 B</left_quota>\n<cache_art>3</cache_art>\n<cache_size>2 KB</cache_size>\n\
         <logfile>/log/sabnzbd.log</logfile>\n<weblogfile>/log/sabnzbd.html</weblogfile>\n\
         <webdir>/ui</webdir>\n<loglevel>1</loglevel>\n\
         <folders><item>orphan1</item>\n</folders>\n<configfn>/cfg/sabnzbd.ini</configfn>\n\
         <warnings><warning><type>WARNING</type>\n<text>Something odd</text>\n\
         <time>1699999995</time>\n<origin>interface123</origin>\n</warning>\n</warnings>\n\
         <uptime>1h</uptime>\n<color_scheme>Default</color_scheme>\n\
         <confighelpuri>https://sabnzbd.org/wiki/configuration/4.5/</confighelpuri>\n\
         <pid>4242</pid>\n<active_lang>en</active_lang>\n<rtl>False</rtl>\n\
         <my_lcldata></my_lcldata>\n<my_home></my_home>\n<url_base></url_base>\n\
         <windows>False</windows>\n<macos>False</macos>\n<power_options>False</power_options>\n\
         <pp_pause_event>False</pp_pause_event>\n<new_release></new_release>\n\
         <new_rel_url></new_rel_url>\n<cache_buster>4.5.0-fake</cache_buster>\n\
         <delayed_assembler>0</delayed_assembler>\n\
         <loadavg>0.10 | 0.20 | 0.30</loadavg>\n<pystone>0</pystone>\n\
         <downloaddir>/incomplete</downloaddir>\n<downloaddirspeed>0</downloaddirspeed>\n\
         <completedir>/complete</completedir>\n<completedirspeed>0</completedirspeed>\n\
         <internetbandwidth>0</internetbandwidth>\n\
         <active_socks5_proxy></active_socks5_proxy>\n<localipv4>192.168.0.2</localipv4>\n\
         <publicipv4></publicipv4>\n<ipv6></ipv6>\n<dnslookup></dnslookup>\n\
         <servers><server><servername>news.example.com</servername>\n\
         <serveractive>True</serveractive>\n<serveractiveconn>1</serveractiveconn>\n\
         <servertotalconn>8</servertotalconn>\n\
         <serverconnections><slot><thrdnum>1</thrdnum>\n<art_name>&lt;abc@example&gt;</art_name>\n\
         <nzf_name>a.rar</nzf_name>\n<nzo_name>First.Release</nzo_name>\n</slot>\n\
         </serverconnections>\n<serverssl>True</serverssl>\n\
         <serversslinfo>TLSv1.3</serversslinfo>\n<serveripaddress>203.0.113.9</serveripaddress>\n\
         <servercanonname></servercanonname>\n<serverwarning></serverwarning>\n\
         <servererror></servererror>\n<serverpriority>0</serverpriority>\n\
         <serveroptional>False</serveroptional>\n<serverbps>1.0 M</serverbps>\n</server>\n\
         </servers>\n</status>\n\n"
    );
    assert_eq!(r.body, want);
}
