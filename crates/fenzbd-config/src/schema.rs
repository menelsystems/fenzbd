//! Generated from `docs/spec/config.md` section 5 (322 flat options).
//!
//! One declaration per option: Rust field = ini keyword, kind, default, constraints.
//! See `macros.rs` for what is derived from each line.

use crate::config::Config;
use crate::consts;

option_struct! {
    /// `[misc]`: general, download, post-processing, web and email options.
    pub struct MiscConfig {
        options {
            /// `config_conversion_version`; default `0` (cfg.py:395).
            config_conversion_version: Int = 0;
            /// `helpful_warnings`; default `1` (cfg.py:398).
            helpful_warnings: Bool = true;
            /// `queue_complete`; default `""` (cfg.py:400).
            queue_complete: Str = "";
            /// `queue_complete_pers`; default `0` (cfg.py:401).
            queue_complete_pers: Bool = false;
            /// `bandwidth_perc`; default `100`; spec constraints: min=0; max=100 (cfg.py:402).
            bandwidth_perc: Int = 100, min(0), max(100);
            /// `refresh_rate`; default `0` (cfg.py:403).
            refresh_rate: Int = 0;
            /// `interface_settings`; default `""` (cfg.py:404).
            interface_settings: Str = "";
            /// `queue_limit`; default `20`; spec constraints: min=0 (cfg.py:408).
            queue_limit: Int = 20, min(0);
            /// `config_lock` (var `configlock`); default `0` (cfg.py:410).
            config_lock: Bool = false;
            /// `fixed_ports`; default `0`; spec constraints: public=False (cfg.py:416).
            fixed_ports: Bool = false, hidden();
            /// `notified_new_skin`; default `0` (cfg.py:417).
            notified_new_skin: Int = 0;
            /// `direct_unpack_tested`; default `0`; spec constraints: public=False (cfg.py:418).
            direct_unpack_tested: Bool = false, hidden();
            /// `sorters_converted`; default `0`; spec constraints: public=False (cfg.py:419).
            sorters_converted: Bool = false, hidden();
            /// `check_new_rel` (var `version_check`); default `1` (cfg.py:425).
            check_new_rel: Int = 1;
            /// `auto_browser` (var `autobrowser`); default `1` (cfg.py:426).
            auto_browser: Bool = true;
            /// `language`; default `'en'` (cfg.py:427).
            language: Str = "en";
            /// `enable_https_verification`; default `1` (cfg.py:428).
            enable_https_verification: Bool = true;
            /// `host` (var `web_host`); default `DEF_HOST`; spec constraints: validation=validate_host; validator `validate_host` is environment dependent and not enforced here (cfg.py:429).
            host: Str = consts::DEF_HOST;
            /// `port` (var `web_port`); default `DEF_PORT`; spec constraints: min=0; max=65535 (cfg.py:430).
            port: Int = consts::DEF_PORT, min(0), max(65535);
            /// `https_port`; default `""` (cfg.py:431).
            https_port: Str = "";
            /// `username`; default `""` (cfg.py:432).
            username: Str = "";
            /// `password`; default `""` (cfg.py:433).
            password: Password = "";
            /// `bandwidth_max`; default `""` (cfg.py:434).
            bandwidth_max: Str = "";
            /// `cache_limit`; default `""` (cfg.py:435).
            cache_limit: Str = "";
            /// `web_color`; default `DEF_STD_WEB_COLOR`; spec constraints: validation=validate_color_scheme; validator `validate_color_scheme` is environment dependent and not enforced here (cfg.py:436).
            web_color: Str = consts::DEF_STD_WEB_COLOR;
            /// `https_cert`; default `DEF_HTTPS_CERT_FILE`; spec constraints: create=False (cfg.py:437).
            https_cert: Dir = consts::DEF_HTTPS_CERT_FILE;
            /// `https_key`; default `DEF_HTTPS_KEY_FILE`; spec constraints: create=False (cfg.py:438).
            https_key: Dir = consts::DEF_HTTPS_KEY_FILE;
            /// `https_chain`; default `""`; spec constraints: create=False (cfg.py:439).
            https_chain: Dir = "";
            /// `enable_https`; default `0` (cfg.py:440).
            enable_https: Bool = false;
            /// `inet_exposure`; default `0`; spec constraints: protect=True (cfg.py:442).
            inet_exposure: Int = 0, protect();
            /// `api_key`; default `create_api_key()`; generated (uuid4 hex) on first load when empty (cfg.py:443).
            api_key: SecretStr = "";
            /// `nzb_key`; default `create_api_key()`; generated (uuid4 hex) on first load when empty (cfg.py:444).
            nzb_key: SecretStr = "";
            /// `socks5_proxy_url`; default `""` (cfg.py:445).
            socks5_proxy_url: Str = "";
            /// `permissions`; default `""`; spec constraints: validation=validate_permissions (cfg.py:450).
            permissions: Str = "", permissions();
            /// `download_dir`; default `DEF_DOWNLOAD_DIR`; spec constraints: validation=validate_download_vs_complete_dir; create=False; apply_permissions=True; validator `validate_download_vs_complete_dir` is environment dependent and not enforced here (cfg.py:451).
            download_dir: Dir = consts::DEF_DOWNLOAD_DIR;
            /// `download_free`; default `DEF_DOWNLOAD_FREE` (cfg.py:459).
            download_free: Str = consts::DEF_DOWNLOAD_FREE;
            /// `complete_dir`; default `DEF_COMPLETE_DIR`; spec constraints: validation=validate_download_vs_complete_dir; create=False; apply_permissions=True; validator `validate_download_vs_complete_dir` is environment dependent and not enforced here (cfg.py:460).
            complete_dir: Dir = consts::DEF_COMPLETE_DIR;
            /// `complete_free`; default `""` (cfg.py:468).
            complete_free: Str = "";
            /// `fulldisk_autoresume`; default `0` (cfg.py:469).
            fulldisk_autoresume: Bool = false;
            /// `script_dir`; default `""`; spec constraints: validation=validate_scriptdir_not_appdir; writable=False; validator `validate_scriptdir_not_appdir` is environment dependent and not enforced here (cfg.py:470).
            script_dir: Dir = "";
            /// `nzb_backup_dir`; default `DEF_NZBBACK_DIR` (cfg.py:471).
            nzb_backup_dir: Dir = consts::DEF_NZBBACK_DIR;
            /// `admin_dir`; default `DEF_ADMIN_DIR`; spec constraints: validation=validate_safedir; validator `validate_safedir` is environment dependent and not enforced here (cfg.py:472).
            admin_dir: Dir = consts::DEF_ADMIN_DIR;
            /// `backup_dir`; default `""` (cfg.py:473).
            backup_dir: Dir = "";
            /// `dirscan_dir`; default `""`; spec constraints: writable=False (cfg.py:474).
            dirscan_dir: Dir = "";
            /// `dirscan_speed`; default `DEF_SCANRATE`; spec constraints: min=0; max=3600 (cfg.py:475).
            dirscan_speed: Int = consts::DEF_SCANRATE, min(0), max(3600);
            /// `password_file`; default `''`; spec constraints: create=False (cfg.py:476).
            password_file: Dir = "";
            /// `log_dir`; default `'logs'`; spec constraints: validation=validate_default_if_empty (cfg.py:477).
            log_dir: Dir = "logs", default_if_empty("logs");
            /// `max_art_tries`; default `3`; spec constraints: min=2 (cfg.py:483).
            max_art_tries: Int = 3, min(2);
            /// `top_only`; default `0` (cfg.py:484).
            top_only: Bool = false;
            /// `sfv_check`; default `1` (cfg.py:485).
            sfv_check: Bool = true;
            /// `script_can_fail`; default `0` (cfg.py:486).
            script_can_fail: Bool = false;
            /// `enable_recursive`; default `1` (cfg.py:487).
            enable_recursive: Bool = true;
            /// `flat_unpack`; default `0` (cfg.py:488).
            flat_unpack: Bool = false;
            /// `pre_check`; default `0` (cfg.py:489).
            pre_check: Bool = false;
            /// `nice`; default `""`; spec constraints: validation=clean_nice_ionice_parameters; validator `clean_nice_ionice_parameters` is environment dependent and not enforced here (cfg.py:490).
            nice: Str = "";
            /// `win_process_prio`; default `3` (cfg.py:491).
            win_process_prio: Int = 3;
            /// `ionice`; default `""`; spec constraints: validation=clean_nice_ionice_parameters; validator `clean_nice_ionice_parameters` is environment dependent and not enforced here (cfg.py:492).
            ionice: Str = "";
            /// `fail_hopeless_jobs`; default `1` (cfg.py:493).
            fail_hopeless_jobs: Bool = true;
            /// `fast_fail`; default `1` (cfg.py:494).
            fast_fail: Bool = true;
            /// `auto_disconnect` (var `autodisconnect`); default `1` (cfg.py:495).
            auto_disconnect: Bool = true;
            /// `pre_script`; default `'None'`; spec constraints: validation=validate_script; validator `validate_script` is environment dependent and not enforced here (cfg.py:496).
            pre_script: Str = "None";
            /// `end_queue_script`; default `'None'`; spec constraints: validation=validate_script; validator `validate_script` is environment dependent and not enforced here (cfg.py:497).
            end_queue_script: Str = "None";
            /// `no_dupes`; default `0` (cfg.py:498).
            no_dupes: Int = 0;
            /// `no_series_dupes`; default `0` (cfg.py:499 # Kept for converting to no_smart_dupes).
            no_series_dupes: Int = 0;
            /// `no_smart_dupes`; default `0` (cfg.py:500).
            no_smart_dupes: Int = 0;
            /// `dupes_propercheck`; default `1` (cfg.py:501).
            dupes_propercheck: Bool = true;
            /// `pause_on_pwrar`; default `1` (cfg.py:502).
            pause_on_pwrar: Int = 1;
            /// `ignore_samples`; default `0` (cfg.py:503).
            ignore_samples: Bool = false;
            /// `deobfuscate_final_filenames`; default `1` (cfg.py:504).
            deobfuscate_final_filenames: Bool = true;
            /// `auto_sort`; default `""` (cfg.py:505).
            auto_sort: Str = "";
            /// `direct_unpack`; default `0` (cfg.py:506).
            direct_unpack: Bool = false;
            /// `propagation_delay`; default `0`; spec constraints: min=0 (cfg.py:507).
            propagation_delay: Int = 0, min(0);
            /// `folder_rename`; default `1` (cfg.py:508).
            folder_rename: Bool = true;
            /// `replace_spaces`; default `0` (cfg.py:509).
            replace_spaces: Bool = false;
            /// `replace_underscores`; default `0` (cfg.py:510).
            replace_underscores: Bool = false;
            /// `replace_dots`; default `0` (cfg.py:511).
            replace_dots: Bool = false;
            /// `safe_postproc`; default `1` (cfg.py:512).
            safe_postproc: Bool = true;
            /// `pause_on_post_processing`; default `0` (cfg.py:513).
            pause_on_post_processing: Bool = false;
            /// `enable_all_par`; default `0` (cfg.py:514).
            enable_all_par: Bool = false;
            /// `sanitize_safe`; default `0` (cfg.py:515).
            sanitize_safe: Bool = false;
            /// `cleanup_list`; default `[]`; spec constraints: validation=cleanup_list_validator (cfg.py:516).
            cleanup_list: List = &[], cleanup();
            /// `unwanted_extensions`; default `[]`; spec constraints: validation=lower_case_ext (cfg.py:517).
            unwanted_extensions: List = &[], lower_ext();
            /// `action_on_unwanted_extensions`; default `0` (cfg.py:518).
            action_on_unwanted_extensions: Int = 0;
            /// `unwanted_extensions_mode`; default `0` (cfg.py:519).
            unwanted_extensions_mode: Int = 0;
            /// `new_nzb_on_failure`; default `0` (cfg.py:520).
            new_nzb_on_failure: Bool = false;
            /// `history_retention`; default `'0'` (cfg.py:521 # Kept for converting to split option).
            history_retention: Str = "0";
            /// `history_retention_option`; default `'all'` (cfg.py:522).
            history_retention_option: Str = "all";
            /// `history_retention_number`; default `0`; spec constraints: min=1 (cfg.py:523).
            history_retention_number: Int = 0, min(1);
            /// `quota_size`; default `""` (cfg.py:525).
            quota_size: Str = "";
            /// `quota_day`; default `""` (cfg.py:526).
            quota_day: Str = "";
            /// `quota_resume`; default `0` (cfg.py:527).
            quota_resume: Bool = false;
            /// `quota_period`; default `'m'` (cfg.py:528).
            quota_period: Str = "m";
            /// `enable_tv_sorting`; default `0`; spec constraints: public=False (cfg.py:533).
            enable_tv_sorting: Bool = false, hidden();
            /// `tv_sort_string`; default `""`; spec constraints: public=False (cfg.py:534).
            tv_sort_string: Str = "", hidden();
            /// `tv_categories`; default `['tv']`; spec constraints: public=False (cfg.py:535).
            tv_categories: List = &["tv"], hidden();
            /// `enable_movie_sorting`; default `0`; spec constraints: public=False (cfg.py:537).
            enable_movie_sorting: Bool = false, hidden();
            /// `movie_sort_string`; default `""`; spec constraints: public=False (cfg.py:538).
            movie_sort_string: Str = "", hidden();
            /// `movie_sort_extra`; default `'-cd%1'`; spec constraints: public=False; strip=False (cfg.py:539).
            movie_sort_extra: Str = "-cd%1", hidden(), no_strip();
            /// `movie_categories`; default `['movies']`; spec constraints: public=False (cfg.py:540).
            movie_categories: List = &["movies"], hidden();
            /// `enable_date_sorting`; default `0`; spec constraints: public=False (cfg.py:542).
            enable_date_sorting: Bool = false, hidden();
            /// `date_sort_string`; default `""`; spec constraints: public=False (cfg.py:543).
            date_sort_string: Str = "", hidden();
            /// `date_categories`; default `['tv']`; spec constraints: public=False (cfg.py:544).
            date_categories: List = &["tv"], hidden();
            /// `enable_nzbsearch`; default `1` (cfg.py:549).
            enable_nzbsearch: Bool = true;
            /// `schedlines` (var `schedules`); default `[]` (cfg.py:550).
            schedlines: List = &[];
            /// `rss_rate`; default `60`; spec constraints: min=15; max=24 * 60 (cfg.py:551).
            rss_rate: Int = 60, min(15), max(1440);
            /// `ampm`; default `0` (cfg.py:557).
            ampm: Bool = false;
            /// `start_paused`; default `0` (cfg.py:558).
            start_paused: Bool = false;
            /// `preserve_paused_state`; default `0` (cfg.py:559).
            preserve_paused_state: Bool = false;
            /// `enable_par_cleanup`; default `1` (cfg.py:560).
            enable_par_cleanup: Bool = true;
            /// `process_unpacked_par2`; default `1` (cfg.py:561).
            process_unpacked_par2: Bool = true;
            /// `enable_unrar`; default `1` (cfg.py:562).
            enable_unrar: Bool = true;
            /// `enable_7zip`; default `1` (cfg.py:563).
            enable_7zip: Bool = true;
            /// `enable_filejoin`; default `1` (cfg.py:564).
            enable_filejoin: Bool = true;
            /// `enable_tsjoin`; default `1` (cfg.py:565).
            enable_tsjoin: Bool = true;
            /// `enable_tar`; default `1` (cfg.py:566).
            enable_tar: Bool = true;
            /// `overwrite_files`; default `0` (cfg.py:567).
            overwrite_files: Bool = false;
            /// `ignore_unrar_dates`; default `0` (cfg.py:568).
            ignore_unrar_dates: Bool = false;
            /// `backup_for_duplicates`; default `0` (cfg.py:569).
            backup_for_duplicates: Bool = false;
            /// `wait_for_dfolder`; default `0` (cfg.py:570).
            wait_for_dfolder: Bool = false;
            /// `rss_filenames`; default `0` (cfg.py:571).
            rss_filenames: Bool = false;
            /// `api_logging`; default `1` (cfg.py:572).
            api_logging: Bool = true;
            /// `disable_archive`; default `0` (cfg.py:573).
            disable_archive: Bool = false;
            /// `warn_dupl_jobs`; default `0` (cfg.py:574).
            warn_dupl_jobs: Bool = false;
            /// `keep_awake`; default `1` (cfg.py:576).
            keep_awake: Bool = true;
            /// `tray_icon`; default `1` (cfg.py:577).
            tray_icon: Bool = true;
            /// `allow_incomplete_nzb`; default `0` (cfg.py:578).
            allow_incomplete_nzb: Bool = false;
            /// `enable_broadcast`; default `1` (cfg.py:579).
            enable_broadcast: Bool = true;
            /// `ipv6_hosting`; default `0` (cfg.py:580).
            ipv6_hosting: Bool = false;
            /// `ipv6_staging`; default `0` (cfg.py:581).
            ipv6_staging: Bool = false;
            /// `api_warnings`; default `1`; spec constraints: protect=True (cfg.py:582).
            api_warnings: Bool = true, protect();
            /// `no_penalties`; default `0` (cfg.py:583).
            no_penalties: Bool = false;
            /// `x_frame_options`; default `1` (cfg.py:584).
            x_frame_options: Bool = true;
            /// `allow_old_ssl_tls`; default `0` (cfg.py:585).
            allow_old_ssl_tls: Bool = false;
            /// `enable_season_sorting`; default `1` (cfg.py:586).
            enable_season_sorting: Bool = true;
            /// `verify_xff_header`; default `1`; spec constraints: protect=True (cfg.py:587).
            verify_xff_header: Bool = true, protect();
            /// `direct_write`; default `1` (cfg.py:588).
            direct_write: Bool = true;
            /// `direct_decode`; default `1` (cfg.py:589).
            direct_decode: Bool = true;
            /// `par2_quick_verify`; default `1` (cfg.py:590).
            par2_quick_verify: Bool = true;
            /// `par2_threads`; default `0`; spec constraints: min=0 (cfg.py:591).
            par2_threads: Int = 0, min(0);
            /// `par2_file_threads`; default `0`; spec constraints: min=0 (cfg.py:592).
            par2_file_threads: Int = 0, min(0);
            /// `rss_odd_titles`; default `['nzbindex.nl/', 'nzbindex.com/', 'nzbclub.com/']` (cfg.py:595).
            rss_odd_titles: List = &["nzbindex.nl/", "nzbindex.com/", "nzbclub.com/"];
            /// `quick_check_ext_ignore`; default `['nfo', 'sfv', 'srr']`; spec constraints: validation=lower_case_ext (cfg.py:596).
            quick_check_ext_ignore: List = &["nfo", "sfv", "srr"], lower_ext();
            /// `req_completion_rate`; default `100.2`; spec constraints: min=100; max=200 (cfg.py:597).
            req_completion_rate: Float = 100.2, fmin(100.0), fmax(200.0);
            /// `selftest_host`; default `'self-test.sabnzbd.org'` (cfg.py:598).
            selftest_host: Str = "self-test.sabnzbd.org";
            /// `movie_rename_limit`; default `'100M'` (cfg.py:599).
            movie_rename_limit: Str = "100M";
            /// `episode_rename_limit`; default `'20M'` (cfg.py:600).
            episode_rename_limit: Str = "20M";
            /// `size_limit`; default `'0'` (cfg.py:601).
            size_limit: Str = "0";
            /// `direct_unpack_threads`; default `3`; spec constraints: min=1 (cfg.py:602).
            direct_unpack_threads: Int = 3, min(1);
            /// `history_limit`; default `10`; spec constraints: min=0 (cfg.py:603).
            history_limit: Int = 10, min(0);
            /// `wait_ext_drive`; default `5`; spec constraints: min=1; max=60 (cfg.py:604).
            wait_ext_drive: Int = 5, min(1), max(60);
            /// `max_foldername_length`; default `DEF_FOLDER_MAX`; spec constraints: min=20; max=65000 (cfg.py:605).
            max_foldername_length: Int = consts::DEF_FOLDER_MAX, min(20), max(65000);
            /// `nomedia_marker` (var `marker_file`); default `""` (cfg.py:606).
            nomedia_marker: Str = "";
            /// `ipv6_servers`; default `1` (cfg.py:607).
            ipv6_servers: Bool = true;
            /// `url_base`; default `''`; spec constraints: validation=validate_url_base (cfg.py:608).
            url_base: Str = "", url_base();
            /// `host_whitelist`; default `[]`; spec constraints: validation=all_lowercase (cfg.py:609).
            host_whitelist: List = &[], lower();
            /// `local_ranges`; default `[]`; spec constraints: protect=True (cfg.py:610).
            local_ranges: List = &[], protect();
            /// `xff_trusted_hosts`; default `[]`; spec constraints: protect=True (cfg.py:611).
            xff_trusted_hosts: List = &[], protect();
            /// `max_url_retries`; default `10`; spec constraints: min=1 (cfg.py:612).
            max_url_retries: Int = 10, min(1);
            /// `downloader_sleep_time`; default `10`; spec constraints: min=0 (cfg.py:613).
            downloader_sleep_time: Int = 10, min(0);
            /// `receive_threads`; default `2`; spec constraints: min=1 (cfg.py:614).
            receive_threads: Int = 2, min(1);
            /// `switchinterval`; default `0.005`; spec constraints: min=0.001 (cfg.py:615).
            switchinterval: Float = 0.005, fmin(0.001);
            /// `ssdp_broadcast_interval`; default `15`; spec constraints: min=1; max=600 (cfg.py:616).
            ssdp_broadcast_interval: Int = 15, min(1), max(600);
            /// `ext_rename_ignore`; default `[]`; spec constraints: validation=lower_case_ext (cfg.py:617).
            ext_rename_ignore: List = &[], lower_ext();
            /// `unrar_parameters`; default `""`; spec constraints: validation=supported_unrar_parameters; validator `supported_unrar_parameters` is environment dependent and not enforced here (cfg.py:618).
            unrar_parameters: Str = "";
            /// `outgoing_nntp_ip`; default `""` (cfg.py:619).
            outgoing_nntp_ip: Str = "";
            /// `email_server`; default `""`; spec constraints: validation=validate_server; validator `validate_server` is environment dependent and not enforced here (cfg.py:626).
            email_server: Str = "";
            /// `email_to`; default `[]`; spec constraints: validation=validate_email; validator `validate_email` is environment dependent and not enforced here (cfg.py:627).
            email_to: List = &[];
            /// `email_from`; default `""`; spec constraints: validation=validate_email; validator `validate_email` is environment dependent and not enforced here (cfg.py:628).
            email_from: Str = "";
            /// `email_account`; default `""` (cfg.py:629).
            email_account: Str = "";
            /// `email_pwd`; default `""` (cfg.py:630).
            email_pwd: Password = "";
            /// `email_endjob`; default `0`; spec constraints: min=0; max=2 (cfg.py:631).
            email_endjob: Int = 0, min(0), max(2);
            /// `email_full`; default `0` (cfg.py:632).
            email_full: Bool = false;
            /// `email_dir`; default `""`; spec constraints: protect=True (cfg.py:634).
            email_dir: Dir = "", protect();
            /// `email_rss`; default `0` (cfg.py:635).
            email_rss: Bool = false;
            /// `email_cats`; default `['*']` (cfg.py:636).
            email_cats: List = &["*"];
        }
    }
}

option_struct! {
    /// `[logging]`: log level and rotation.
    pub struct LoggingConfig {
        options {
            /// `log_level`; default `1`; spec constraints: min=-1; max=2 (cfg.py:405).
            log_level: Int = 1, min(-1), max(2);
            /// `max_log_size` (var `log_size`); default `5242880` (cfg.py:406).
            max_log_size: Int = 5242880;
            /// `log_backups`; default `5`; spec constraints: min=1; max=1024 (cfg.py:407).
            log_backups: Int = 5, min(1), max(1024);
        }
    }
}

option_struct! {
    /// `[ncenter]`: macOS Notification Center.
    pub struct NcenterConfig {
        options {
            /// `ncenter_enable`; default `sabnzbd.MACOS (expr)` (cfg.py:639).
            ncenter_enable: Bool = cfg!(target_os = "macos");
            /// `ncenter_cats`; default `['*']` (cfg.py:640).
            ncenter_cats: List = &["*"];
            /// `ncenter_prio_startup`; default `0` (cfg.py:641).
            ncenter_prio_startup: Bool = false;
            /// `ncenter_prio_download`; default `0` (cfg.py:642).
            ncenter_prio_download: Bool = false;
            /// `ncenter_prio_pause_resume`; default `0` (cfg.py:643).
            ncenter_prio_pause_resume: Bool = false;
            /// `ncenter_prio_pp`; default `0` (cfg.py:644).
            ncenter_prio_pp: Bool = false;
            /// `ncenter_prio_complete`; default `1` (cfg.py:645).
            ncenter_prio_complete: Bool = true;
            /// `ncenter_prio_failed`; default `1` (cfg.py:646).
            ncenter_prio_failed: Bool = true;
            /// `ncenter_prio_disk_full`; default `1` (cfg.py:647).
            ncenter_prio_disk_full: Bool = true;
            /// `ncenter_prio_quota`; default `1` (cfg.py:648).
            ncenter_prio_quota: Bool = true;
            /// `ncenter_prio_new_login`; default `0` (cfg.py:649).
            ncenter_prio_new_login: Bool = false;
            /// `ncenter_prio_warning`; default `0` (cfg.py:650).
            ncenter_prio_warning: Bool = false;
            /// `ncenter_prio_error`; default `0` (cfg.py:651).
            ncenter_prio_error: Bool = false;
            /// `ncenter_prio_queue_done`; default `0` (cfg.py:652).
            ncenter_prio_queue_done: Bool = false;
            /// `ncenter_prio_other`; default `1` (cfg.py:653).
            ncenter_prio_other: Bool = true;
        }
    }
}

option_struct! {
    /// `[acenter]`: Windows notifications.
    pub struct AcenterConfig {
        options {
            /// `acenter_enable`; default `sabnzbd.WINDOWS (expr)` (cfg.py:656).
            acenter_enable: Bool = cfg!(windows);
            /// `acenter_cats`; default `['*']` (cfg.py:657).
            acenter_cats: List = &["*"];
            /// `acenter_prio_startup`; default `0` (cfg.py:658).
            acenter_prio_startup: Bool = false;
            /// `acenter_prio_download`; default `0` (cfg.py:659).
            acenter_prio_download: Bool = false;
            /// `acenter_prio_pause_resume`; default `0` (cfg.py:660).
            acenter_prio_pause_resume: Bool = false;
            /// `acenter_prio_pp`; default `0` (cfg.py:661).
            acenter_prio_pp: Bool = false;
            /// `acenter_prio_complete`; default `1` (cfg.py:662).
            acenter_prio_complete: Bool = true;
            /// `acenter_prio_failed`; default `1` (cfg.py:663).
            acenter_prio_failed: Bool = true;
            /// `acenter_prio_disk_full`; default `1` (cfg.py:664).
            acenter_prio_disk_full: Bool = true;
            /// `acenter_prio_quota`; default `1` (cfg.py:665).
            acenter_prio_quota: Bool = true;
            /// `acenter_prio_new_login`; default `0` (cfg.py:666).
            acenter_prio_new_login: Bool = false;
            /// `acenter_prio_warning`; default `0` (cfg.py:667).
            acenter_prio_warning: Bool = false;
            /// `acenter_prio_error`; default `0` (cfg.py:668).
            acenter_prio_error: Bool = false;
            /// `acenter_prio_queue_done`; default `0` (cfg.py:669).
            acenter_prio_queue_done: Bool = false;
            /// `acenter_prio_other`; default `1` (cfg.py:670).
            acenter_prio_other: Bool = true;
        }
    }
}

option_struct! {
    /// `[ntfosd]`: Linux desktop (libnotify) notifications.
    pub struct NtfosdConfig {
        options {
            /// `ntfosd_enable`; default `not sabnzbd.WINDOWS and (not sabnzbd.MACOS) (expr)` (cfg.py:673).
            ntfosd_enable: Bool = cfg!(not(any(windows, target_os = "macos")));
            /// `ntfosd_cats`; default `['*']` (cfg.py:674).
            ntfosd_cats: List = &["*"];
            /// `ntfosd_prio_startup`; default `0` (cfg.py:675).
            ntfosd_prio_startup: Bool = false;
            /// `ntfosd_prio_download`; default `0` (cfg.py:676).
            ntfosd_prio_download: Bool = false;
            /// `ntfosd_prio_pause_resume`; default `0` (cfg.py:677).
            ntfosd_prio_pause_resume: Bool = false;
            /// `ntfosd_prio_pp`; default `0` (cfg.py:678).
            ntfosd_prio_pp: Bool = false;
            /// `ntfosd_prio_complete`; default `1` (cfg.py:679).
            ntfosd_prio_complete: Bool = true;
            /// `ntfosd_prio_failed`; default `1` (cfg.py:680).
            ntfosd_prio_failed: Bool = true;
            /// `ntfosd_prio_disk_full`; default `1` (cfg.py:681).
            ntfosd_prio_disk_full: Bool = true;
            /// `ntfosd_prio_quota`; default `1` (cfg.py:682).
            ntfosd_prio_quota: Bool = true;
            /// `ntfosd_prio_new_login`; default `0` (cfg.py:683).
            ntfosd_prio_new_login: Bool = false;
            /// `ntfosd_prio_warning`; default `0` (cfg.py:684).
            ntfosd_prio_warning: Bool = false;
            /// `ntfosd_prio_error`; default `0` (cfg.py:685).
            ntfosd_prio_error: Bool = false;
            /// `ntfosd_prio_queue_done`; default `0` (cfg.py:686).
            ntfosd_prio_queue_done: Bool = false;
            /// `ntfosd_prio_other`; default `1` (cfg.py:687).
            ntfosd_prio_other: Bool = true;
        }
    }
}

option_struct! {
    /// `[prowl]`: Prowl push notifications.
    pub struct ProwlConfig {
        options {
            /// `prowl_enable`; default `0` (cfg.py:690).
            prowl_enable: Bool = false;
            /// `prowl_cats`; default `['*']` (cfg.py:691).
            prowl_cats: List = &["*"];
            /// `prowl_apikey`; default `""` (cfg.py:692).
            prowl_apikey: SecretStr = "";
            /// `prowl_prio_startup`; default `-3` (cfg.py:693).
            prowl_prio_startup: Int = -3;
            /// `prowl_prio_download`; default `-3` (cfg.py:694).
            prowl_prio_download: Int = -3;
            /// `prowl_prio_pause_resume`; default `-3` (cfg.py:695).
            prowl_prio_pause_resume: Int = -3;
            /// `prowl_prio_pp`; default `-3` (cfg.py:696).
            prowl_prio_pp: Int = -3;
            /// `prowl_prio_complete`; default `0` (cfg.py:697).
            prowl_prio_complete: Int = 0;
            /// `prowl_prio_failed`; default `1` (cfg.py:698).
            prowl_prio_failed: Int = 1;
            /// `prowl_prio_disk_full`; default `1` (cfg.py:699).
            prowl_prio_disk_full: Int = 1;
            /// `prowl_prio_quota`; default `0` (cfg.py:700).
            prowl_prio_quota: Int = 0;
            /// `prowl_prio_new_login`; default `-3` (cfg.py:701).
            prowl_prio_new_login: Int = -3;
            /// `prowl_prio_warning`; default `-3` (cfg.py:702).
            prowl_prio_warning: Int = -3;
            /// `prowl_prio_error`; default `-3` (cfg.py:703).
            prowl_prio_error: Int = -3;
            /// `prowl_prio_queue_done`; default `-3` (cfg.py:704).
            prowl_prio_queue_done: Int = -3;
            /// `prowl_prio_other`; default `0` (cfg.py:705).
            prowl_prio_other: Int = 0;
        }
    }
}

option_struct! {
    /// `[pushover]`: Pushover push notifications.
    pub struct PushoverConfig {
        options {
            /// `pushover_token`; default `""` (cfg.py:708).
            pushover_token: SecretStr = "";
            /// `pushover_userkey`; default `""` (cfg.py:709).
            pushover_userkey: SecretStr = "";
            /// `pushover_device`; default `""` (cfg.py:710).
            pushover_device: Str = "";
            /// `pushover_emergency_expire`; default `3600` (cfg.py:711).
            pushover_emergency_expire: Int = 3600;
            /// `pushover_emergency_retry`; default `60` (cfg.py:712).
            pushover_emergency_retry: Int = 60;
            /// `pushover_enable`; default `0` (cfg.py:713).
            pushover_enable: Bool = false;
            /// `pushover_cats`; default `['*']` (cfg.py:714).
            pushover_cats: List = &["*"];
            /// `pushover_prio_startup`; default `-3` (cfg.py:715).
            pushover_prio_startup: Int = -3;
            /// `pushover_prio_download`; default `-2` (cfg.py:716).
            pushover_prio_download: Int = -2;
            /// `pushover_prio_pause_resume`; default `-2` (cfg.py:717).
            pushover_prio_pause_resume: Int = -2;
            /// `pushover_prio_pp`; default `-3` (cfg.py:718).
            pushover_prio_pp: Int = -3;
            /// `pushover_prio_complete`; default `-1` (cfg.py:719).
            pushover_prio_complete: Int = -1;
            /// `pushover_prio_failed`; default `-1` (cfg.py:720).
            pushover_prio_failed: Int = -1;
            /// `pushover_prio_disk_full`; default `1` (cfg.py:721).
            pushover_prio_disk_full: Int = 1;
            /// `pushover_prio_quota`; default `-1` (cfg.py:722).
            pushover_prio_quota: Int = -1;
            /// `pushover_prio_new_login`; default `-3` (cfg.py:723).
            pushover_prio_new_login: Int = -3;
            /// `pushover_prio_warning`; default `1` (cfg.py:724).
            pushover_prio_warning: Int = 1;
            /// `pushover_prio_error`; default `1` (cfg.py:725).
            pushover_prio_error: Int = 1;
            /// `pushover_prio_queue_done`; default `-3` (cfg.py:726).
            pushover_prio_queue_done: Int = -3;
            /// `pushover_prio_other`; default `-1` (cfg.py:727).
            pushover_prio_other: Int = -1;
        }
    }
}

option_struct! {
    /// `[pushbullet]`: Pushbullet push notifications.
    pub struct PushbulletConfig {
        options {
            /// `pushbullet_enable`; default `0` (cfg.py:730).
            pushbullet_enable: Bool = false;
            /// `pushbullet_cats`; default `['*']` (cfg.py:731).
            pushbullet_cats: List = &["*"];
            /// `pushbullet_apikey`; default `""` (cfg.py:732).
            pushbullet_apikey: SecretStr = "";
            /// `pushbullet_device`; default `""` (cfg.py:733).
            pushbullet_device: Str = "";
            /// `pushbullet_prio_startup`; default `0` (cfg.py:734).
            pushbullet_prio_startup: Bool = false;
            /// `pushbullet_prio_download`; default `0` (cfg.py:735).
            pushbullet_prio_download: Bool = false;
            /// `pushbullet_prio_pause_resume`; default `0` (cfg.py:736).
            pushbullet_prio_pause_resume: Bool = false;
            /// `pushbullet_prio_pp`; default `0` (cfg.py:737).
            pushbullet_prio_pp: Bool = false;
            /// `pushbullet_prio_complete`; default `1` (cfg.py:738).
            pushbullet_prio_complete: Bool = true;
            /// `pushbullet_prio_failed`; default `1` (cfg.py:739).
            pushbullet_prio_failed: Bool = true;
            /// `pushbullet_prio_disk_full`; default `1` (cfg.py:740).
            pushbullet_prio_disk_full: Bool = true;
            /// `pushbullet_prio_quota`; default `1` (cfg.py:741).
            pushbullet_prio_quota: Bool = true;
            /// `pushbullet_prio_new_login`; default `0` (cfg.py:742).
            pushbullet_prio_new_login: Bool = false;
            /// `pushbullet_prio_warning`; default `0` (cfg.py:743).
            pushbullet_prio_warning: Bool = false;
            /// `pushbullet_prio_error`; default `0` (cfg.py:744).
            pushbullet_prio_error: Bool = false;
            /// `pushbullet_prio_queue_done`; default `0` (cfg.py:745).
            pushbullet_prio_queue_done: Bool = false;
            /// `pushbullet_prio_other`; default `1` (cfg.py:746).
            pushbullet_prio_other: Bool = true;
        }
    }
}

option_struct! {
    /// `[apprise]`: Apprise notifications.
    pub struct AppriseConfig {
        options {
            /// `apprise_enable`; default `0` (cfg.py:749).
            apprise_enable: Bool = false;
            /// `apprise_cats`; default `['*']` (cfg.py:750).
            apprise_cats: List = &["*"];
            /// `apprise_urls`; default `""` (cfg.py:751).
            apprise_urls: SecretStr = "";
            /// `apprise_target_startup`; default `""` (cfg.py:752).
            apprise_target_startup: Str = "";
            /// `apprise_target_startup_enable`; default `0` (cfg.py:753).
            apprise_target_startup_enable: Bool = false;
            /// `apprise_target_download`; default `""` (cfg.py:754).
            apprise_target_download: Str = "";
            /// `apprise_target_download_enable`; default `0` (cfg.py:755).
            apprise_target_download_enable: Bool = false;
            /// `apprise_target_pause_resume`; default `""` (cfg.py:756).
            apprise_target_pause_resume: Str = "";
            /// `apprise_target_pause_resume_enable`; default `0` (cfg.py:757).
            apprise_target_pause_resume_enable: Bool = false;
            /// `apprise_target_pp`; default `""` (cfg.py:758).
            apprise_target_pp: Str = "";
            /// `apprise_target_pp_enable`; default `0` (cfg.py:759).
            apprise_target_pp_enable: Bool = false;
            /// `apprise_target_complete`; default `""` (cfg.py:760).
            apprise_target_complete: Str = "";
            /// `apprise_target_complete_enable`; default `1` (cfg.py:761).
            apprise_target_complete_enable: Bool = true;
            /// `apprise_target_failed`; default `""` (cfg.py:762).
            apprise_target_failed: Str = "";
            /// `apprise_target_failed_enable`; default `1` (cfg.py:763).
            apprise_target_failed_enable: Bool = true;
            /// `apprise_target_disk_full`; default `""` (cfg.py:764).
            apprise_target_disk_full: Str = "";
            /// `apprise_target_disk_full_enable`; default `0` (cfg.py:765).
            apprise_target_disk_full_enable: Bool = false;
            /// `apprise_target_quota`; default `""` (cfg.py:766).
            apprise_target_quota: Str = "";
            /// `apprise_target_quota_enable`; default `1` (cfg.py:767).
            apprise_target_quota_enable: Bool = true;
            /// `apprise_target_new_login`; default `""` (cfg.py:768).
            apprise_target_new_login: Str = "";
            /// `apprise_target_new_login_enable`; default `1` (cfg.py:769).
            apprise_target_new_login_enable: Bool = true;
            /// `apprise_target_warning`; default `""` (cfg.py:770).
            apprise_target_warning: Str = "";
            /// `apprise_target_warning_enable`; default `0` (cfg.py:771).
            apprise_target_warning_enable: Bool = false;
            /// `apprise_target_error`; default `""` (cfg.py:772).
            apprise_target_error: Str = "";
            /// `apprise_target_error_enable`; default `0` (cfg.py:773).
            apprise_target_error_enable: Bool = false;
            /// `apprise_target_queue_done`; default `""` (cfg.py:774).
            apprise_target_queue_done: Str = "";
            /// `apprise_target_queue_done_enable` (var `apprise_target_query_done_enable`); default `0` (cfg.py:775).
            apprise_target_queue_done_enable: Bool = false;
            /// `apprise_target_other`; default `""` (cfg.py:776).
            apprise_target_other: Str = "";
            /// `apprise_target_other_enable`; default `1` (cfg.py:777).
            apprise_target_other_enable: Bool = true;
        }
    }
}

option_struct! {
    /// `[nscript]`: notification script.
    pub struct NscriptConfig {
        options {
            /// `nscript_enable`; default `0` (cfg.py:780).
            nscript_enable: Bool = false;
            /// `nscript_cats`; default `['*']` (cfg.py:781).
            nscript_cats: List = &["*"];
            /// `nscript_script`; default `""`; spec constraints: validation=validate_script; validator `validate_script` is environment dependent and not enforced here (cfg.py:782).
            nscript_script: Str = "";
            /// `nscript_parameters`; default `""` (cfg.py:783).
            nscript_parameters: Str = "";
            /// `nscript_prio_startup`; default `0` (cfg.py:784).
            nscript_prio_startup: Bool = false;
            /// `nscript_prio_download`; default `0` (cfg.py:785).
            nscript_prio_download: Bool = false;
            /// `nscript_prio_pause_resume`; default `0` (cfg.py:786).
            nscript_prio_pause_resume: Bool = false;
            /// `nscript_prio_pp`; default `0` (cfg.py:787).
            nscript_prio_pp: Bool = false;
            /// `nscript_prio_complete`; default `1` (cfg.py:788).
            nscript_prio_complete: Bool = true;
            /// `nscript_prio_failed`; default `1` (cfg.py:789).
            nscript_prio_failed: Bool = true;
            /// `nscript_prio_disk_full`; default `1` (cfg.py:790).
            nscript_prio_disk_full: Bool = true;
            /// `nscript_prio_quota`; default `1` (cfg.py:791).
            nscript_prio_quota: Bool = true;
            /// `nscript_prio_new_login`; default `0` (cfg.py:792).
            nscript_prio_new_login: Bool = false;
            /// `nscript_prio_warning`; default `0` (cfg.py:793).
            nscript_prio_warning: Bool = false;
            /// `nscript_prio_error`; default `0` (cfg.py:794).
            nscript_prio_error: Bool = false;
            /// `nscript_prio_queue_done`; default `0` (cfg.py:795).
            nscript_prio_queue_done: Bool = false;
            /// `nscript_prio_other`; default `1` (cfg.py:796).
            nscript_prio_other: Bool = true;
        }
    }
}

flat_sections! {
    misc: MiscConfig,
    logging: LoggingConfig,
    ncenter: NcenterConfig,
    acenter: AcenterConfig,
    ntfosd: NtfosdConfig,
    prowl: ProwlConfig,
    pushover: PushoverConfig,
    pushbullet: PushbulletConfig,
    apprise: AppriseConfig,
    nscript: NscriptConfig,
}
