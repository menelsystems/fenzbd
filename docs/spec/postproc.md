# SABnzbd post-processing: behavioural spec

Source root: `sabnzbd/` of the reference tree. Citations are `file:line`. `pp` = postproc.py, `nu` = newsunpack.py,
`p2f` = par2file.py, `p2r` = par2repair.py, `du` = directunpacker.py, `deo` = deobfuscate_filenames.py,
`fs` = filesystem.py, `misc` = misc.py, `sort` = sorting.py, `cfg` = cfg.py.

IMPORTANT FINDINGS (differ from naive assumptions)
- The par2 verify/repair engine is NOT in Python. It is the C++ `sabctools.Par2Repairer` (p2r:94). Python only builds the
  file list, wires callbacks and interprets result codes. The Rust reimplementation must replace that library, so section 2
  specifies the Python-visible contract (inputs, result codes, messages) plus the on-disk par2 format.
- The "quick check" is NOT 16k-md5 based. It compares a whole-file CRC32 (computed from per-article CRC32s during download)
  and size to the par2 file hash (nu:1466). The par2 "file hash" in `FilePar2Info.filehash` is a CRC32 synthesised from the IFSC
  per-block CRC32s (p2f:299-328), not the MD5 from the FileDesc packet. The 16k MD5 is used only for rename detection.
- `.zip` is extracted by the external 7-Zip binary together with `.7z` (fs:588, nu:344). There is no Python zip code in
  the unpack path. A Rust zip/7z crate replaces `7zz`/`7za`; message mapping in 3.6.
- Unpack of `.tar` exists (nu:1085) and `.ts` joining and numbered file joining (`.001`) exist.
- `MIN_FILE_SIZE` in deo:45 is defined but unused.

---------------------------------------------------------------------------------------------------------------------
## 1. Pipeline order (`process_job`, pp:385-770)

### 1.0 pp level gating
- `pp` int -> (repair, unpack, delete): 0=(F,F,F), 1=(T,F,F), 2=(T,T,F), 3=(T,T,T) (misc:313-334). Letters in history: `{0:"",1:"R",2:"U",3:"D"}` (constants:152).
- In process_job local copies are normalised (pp:411-417): `delete => unpack`, `unpack => repair`. `flag_repair`/`flag_unpack` are local copies
  because they can be changed during the run; `nzo.delete` is read live.
- `delete` (pp 3) gates: deleting archives after successful unpack, deleting joinables, `recover_par2_names` (pp:586), the
  `check_both` rescan of workdir during recursive unpack (nu:318), force_rerun (nu:389).
- `flag_repair` gates par2/SFV/RAR verification (pp:468) and NZB-only redirect (pp:566). With pp=0 par errors are not computed.
  Note `safe_postproc` (default True): if `flag_repair`, `all_ok = all_ok and not par_error` (pp:483).
- `flag_unpack` gates the unpacker call (pp:517). Without unpack, files are still moved to complete dir (leftovers move, pp:537-550).

### 1.1 Step list
1. Init (pp:385-426). `nzo.save_attribs()`. `filename = nzo.final_name`. If `nzo.fail_msg` already set by download: `all_ok=False, par_error=True, unpack_error=1`.
2. Empty-download check (pp:430-445): if `len(globber(download_path)) < 2` (only `__admin__`) -> fail:
   - precheck jobs: msg `Download might fail, only %s of required %s available` (ratio, req_completion_rate)
   - otherwise `Download failed - Not on your server(s)`, `empty=True`.
   - suffix ` - https://sabnzbd.org/not-complete`; `set_unpack_info("Download", emsg)`, status Failed, `flag_repair=flag_unpack=False`, `all_ok=False, par_error=True, unpack_error=1`.
3. `workdir_complete = nzo.download_path` (abort fallback). Notification `("Post-processing", final_name, "pp", cat)` (pp:461).
4. `wait_for_direct_unpacker(nzo)` (pp:465; nu:259): while DU thread alive: notify its lock, `join(2s)`; if stats string unchanged 60 consecutive iterations (>2 min) -> `abort()`.
5. Par stage if `all_ok and flag_repair`: `parring(nzo)` -> `(par_error, re_add)`; if `re_add` return immediately (job went back to queue for more par2 blocks) (pp:468-472). See 1.2.
6. If no active jobs and `autodisconnect`: disconnect servers (pp:475).
7. `sanitize_files(download_path)` (pp:480): every file passed through `renamer(p, p)` which sanitises the filename (fs:224).
8. Missing-articles without par2 (pp:487-495): if `all_ok and nzo.bytes_missing and not nzo.extrapars and safe_postproc`: build_filelists; unless `flag_unpack and enable_unrar and rars` (unrar may recover via REV) -> fail with `Download failed - Not on your server(s) - https://sabnzbd.org/not-complete`, status Failed, `par_error=True`.
9. If `all_ok` (pp:497-575):
   a. `fix_unix_encoding(download_path)` (Linux only; fs:676).
   b. Extraction dir: reuse DirectUnpacker's `unpack_dir_info` if present else `prepare_extraction_path(nzo)` (pp:808) -> `(tmp_workdir_complete, workdir_complete, file_sorter, one_folder, marker_file)`. See 6.4.
   c. If `flag_unpack`: status `Extracting`; `unpacker(nzo, tmp_workdir_complete, one_folder)` -> `(unpack_error, newfiles)` (recursive, section 3). `newfiles = sanitize_files(filelist=newfiles)`. `remove_unwanted_files` (pp:529, 6.3) -> may set `unwanted_failed`, `all_ok=False`.
   d. `if safe_postproc: all_ok = all_ok and not unpack_error` (pp:534).
   e. If still ok: status `Moving`; for each file in `listdir_full(download_path)` not containing `__admin__` (JOB_ADMIN): target = path with download_path replaced by tmp_workdir_complete; `move_to_path(path,new,root=tmp_workdir_complete)`; append to newfiles; on failure `set_unpack_info("Unpack","Failed moving %s to %s")`, `all_ok=False`, break (pp:537-550). Action line "Moving: <filename>".
   f. `set_permissions(tmp_workdir_complete)` always (pp:553, 6.2).
   g. If ok and marker_file: delete marker, drop from newfiles (pp:555).
   h. If ok: `cleanup_list(newfiles, tmp_workdir_complete, skip_nzb=True)`; then if `flag_repair`: `process_nzb_only_download` (pp:1295): if EVERY file in workdir has ext `.nzb`, enqueue each (`pp,script,cat,url,priority` inherited, `dup_check=False`, name = final_name, or `"<final_name> - <nzb filename>"` if >1 file) -> `set_unpack_info("Download","Sent %s to queue")`, `cleanup_empty_directories(tmp_workdir_complete)`, skip rest. Else full `cleanup_list(..., skip_nzb=False)`.
10. If not NZB-only (pp:577-681):
    a. Deobfuscation only if `all_ok or (unwanted_failed and not unpack_error)` (pp:583):
       - if `nzo.delete and process_unpacked_par2` (default T): `recover_par2_names(newfiles)` (section 4.1)
       - if `deobfuscate_final_filenames` (default T): `deobfuscate(nzo,newfiles,final_name)` then `deobfuscate_subtitles` (section 4.2/4.3)
    b. `remove_unwanted_files` again (pp:598); failure sets `all_ok=False, unwanted_failed=True`.
    c. Folder final name (pp:604): if `folder_rename and tmp_workdir_complete and not one_folder`: if not all_ok -> `workdir_complete = tmp.replace("_UNPACK_","_FAILED_")` made unique (`get_unique_dir(create_dir=False)`); `rename_and_collapse_folder(tmp, workdir_complete, newfiles)`; on exception log `Error renaming "%s" to "%s"` and disable sorter.
    d. `job_result`: `-1` if `empty or unwanted_failed`, else `int(par_error) + int(bool(unpack_error))*2` (pp:622-625). This is `SAB_PP_STATUS` for the script.
    e. If `ignore_samples`: `remove_samples(workdir_complete)` (6.5).
    f. If `all_ok and file_sorter.sorter_active and newfiles`: `file_sorter.rename(newfiles, workdir_complete)` -> `(workdir_complete, ok, newfiles)`; `!ok` => unpack_info `Unpack: Failed to move files`, `fail_msg="Failed to move files"`, `all_ok=False` (pp:631-637).
    g. User script ALWAYS run when a valid script is configured, including failed jobs (pp:639-663, section 7).
    h. Email (pp:666): `email_endjob==1` always, `==2` only if `unpack_error or par_error or script_error or unwanted_failed`.
11. Final cleanup `cleanup_list(newfiles, workdir_complete, skip_nzb=False)` if `all_ok and isdir` (pp:684). `all_ok = all_ok and not empty`. `handle_duplicate_alternatives(nzo, all_ok)`.
12. Exception handler (pp:693-715): log, `fail_msg="Post-processing was aborted"`, notification `("Download Failed", filename,"failed",cat)`, status Failed, `par_error=True, all_ok=False`, email endjob(all_ok False, script "" ret 0).
13. `finally`: `par2repair.discard(nzo)` unless re_add (pp:717).
14. After: if `all_ok`: `workdir_complete = one_file_or_folder(workdir_complete)` (descends while dir has exactly 1 entry; pp:1327) then normpath. `nzo.purge_data(delete_all_data=all_ok)` (removes job dir incl. `__admin__` and, when ok, everything). `if par_error or unpack_error in (2,3): try_alt_nzb` (re-fetch `failure` URL if `new_nzb_on_failure`). If `not nzo.pp_active` (cancelled) -> `fail_msg="Post-processing was aborted"`, `all_ok=False`.
15. Status/notify (pp:745-757): ok -> notification `("Download Completed", filename, "complete", cat, {"open_folder": workdir})`, status `Completed`, `fail_msg=""`; else `("Download Failed",..., "failed")`, status `Failed`.
16. History DB insert `add_history_db(nzo, workdir_complete, postproc_time_int_seconds, script_log, script_line)`, then `auto_history_purge()`. `workdir_complete` stored via `clip_path`; `path` column = download_path (database.py:432-847).

### 1.2 `parring` (pp:859-952)
- Load `__verified__` dict (VERIFIED_FILE) from admin dir: `{setname: bool}`. If non-empty and all True -> skip entirely.
- For each finished file call `finalize_crc32()` (combine per-article crc32).
- For each `setname` in `nzo.extrapars` (copy): skip if `ignore_samples and is_sample(setname.lower())`; skip if `verified[setname]` True; else `par2_repair(nzo,setname)` -> `(need_re_add, result)`; `verified[setname]=result`; `par_error |= not result`; `re_add |= need_re_add`.
- If `not par_error`:
  - `build_filelists(check_rar=False)`: if no rars OR `rar_sets_missing_first_volume(rars)` (pp:1030) -> `rar_renamer(nzo)` (3.9).
  - If `not any(verified.values())` (no par2 sets): unpack_info `Repair: [<final_name>] No par2 sets`; if `sfv_check` (default T) and not `verified[""]`: `try_sfv_check` (None = no SFV, True/False); `par_error = (result is False)`; if SFV None and `enable_unrar`: if rars exist `par_error = not try_rar_check(nzo,rars)`; `verified[""] = not par_error`.
- If `re_add`: priority -> `REPAIR_PRIORITY(3)` unless FORCE(2); status `Fetching`; `fail_msg=""`; `NzbQueue.add(nzo)`; downloader resumed; return `(par_error, True)`; process_job returns False (no history row yet).
- Save `__verified__`; if `direct_write` save on-disk data.

### 1.3 SFV (nu:1585-1732, pp:955-984)
- Find `*.sfv` in download_path; if none, any file for which `is_sfv_file` (first 10000 bytes all text bytes `{7,8,9,10,12,13,27} ∪ 0x20..0xFF − {0x7F}`; lines: `^[^;].*\ +[A-Fa-f0-9]{8}$` valid (stop at 10), blank/`;` skipped, anything else => not SFV; needs >=1 valid).
- `parse_sfv`: each non-`;` line `rsplit(maxsplit=1)` -> (name, crc lower), name charset-guessed (`correct_unknown_encoding`).
- Check per file: match by filename -> compare `b"%08x" % crc32`; mismatch fails unless ext in `quick_check_ext_ignore` (default `nfo,sfv,srr`); if no name match but a finished file's crc equals -> rename it to SFV name (create dirs, normpath) and record rename; missing file fails unless ignored ext.
- Failure: `Repair: Some files failed to verify against "<a; b>"`, status Failed, `fail_msg` same. Success: `Repair: Verified successfully using SFV files`. Action lines `Trying SFV verification: ...`, `Verifying: NN/MM`.

### 1.4 RAR check (pp:987-1027)
- Only when no par2 and no SFV. Sort rars with `rar_sort`; take first; status Verifying; `SABRarFile(rar0)`: if `needs_password()` -> `Repair: [setname] RAR-based verification failed: Passworded` and return True (skip); else `testrar()` (run `unrar t`); fail -> `fail_msg="RAR files failed to verify"`, `Repair: [set] RAR-based verification failed: <err>`, return False; success `Repair: [set] RAR files verified successfully`.

---------------------------------------------------------------------------------------------------------------------
## 2. PAR2

### 2.1 Packet formats (p2f:36-46, 168-340)
Packet = header 64 bytes + body (body multiple of 4):
```
0   8  magic "PAR2\0PKT"
8   8  u64le total packet length incl header (multiple of 4, >=64)
16 16  MD5 of bytes [32 .. end) i.e. set_id + type + body
32 16  Recovery Set ID (= MD5 of Main packet body)
48 16  packet type
64 ..  body
```
Types: Main `"PAR 2.0\0Main\0\0\0\0"`, FileDesc `"PAR 2.0\0FileDesc"`, IFSC `"PAR 2.0\0IFSC\0\0\0\0"`, Unicode name `"PAR 2.0\0UniFileN"`, Creator `"PAR 2.0\0Creator\0"`, Recovery slice `"PAR 2.0\0RecvSlic"` (exact: `PAR 2.0\0` + `RecvSlic`).
- Main body: u64 slice size; u32 file count; then file IDs (not read by sabnzbd).
- FileDesc body (offsets in `data` = bytes from packet byte 32): `data[32:48]` file id; `data[48:64]` full-file MD5 (ignored); `data[64:80]` MD5 of first 16 KiB; `data[80:88]` u64 length; `data[88:]` name stripped of `\0`, charset-guessed (`correct_unknown_encoding`).
- Unicode name: `data[32:48]` fileid, `data[48:]` UTF-16LE, rstrip `\0`, NFC-normalised; PRECEDENCE over FileDesc name; undecodable packet discarded.
- IFSC: fileid + repeated 20-byte `(md5 16, crc32 u32le)` per slice. First IFSC per fileid wins.
- Creator: logged only.
- Recovery slice: skipped unread (`seek(pack_len-64)`).
### 2.2 Parser rules (`parse_par2_file`, p2f:168)
- Scan for next `PAR2\0PKT` in 64 KiB chunks (resync after corrupt packet: seek to packet_start+8). Reject packet if len%4, len<64, or len > remaining+16; or MD5 mismatch (packet skipped, resume search 8 bytes after magic).
- `set_id` = set id of FIRST valid non-recovery packet; packets from other sets are ignored.
- Dedupe by packet MD5. For files > `SCAN_LIMIT` (10 MiB): stop once a repeated packet seen and `len(fileinfo)==nr_files==len(crcs)`; smaller files are fully scanned.
- Post-process each FileDesc: needs IFSC crcs, nr_files, slice_size else skipped (no table entry). File CRC32 = fold `crc32_multiply(crc, xpow8n(slice_size)) ^ blockcrc[i]` over full slices, then for the tail (`filesize % slice_size`) `crc32_combine(crc, crc32_zero_unpad(lastcrc, slice_size - tail), tail)`. (Equivalent: CRC32 of file contents; implement by computing the true CRC32 of the concatenated data from block CRCs, removing zero padding of last block.) `blocksize/blockcount` recorded only when `len(crcs) == ceil(size/slice)`.
- Table keyed by (possibly Unicode) filename, sorted by filename (p2f:363). Returns `(set_id_hex, table)`; exception -> `(None, {})`.
- `md5of16k` dict (hash16k -> filename, shared per job) with duplicate handling: same hash with different filename -> `has_duplicate=True`, hash removed from the dict at end (no false renames).
### 2.3 Names, sets (`analyse_par2`, p2f:112)
- Regex `(.*)\.vol(\d*)[+\-](\d*)\.par2` (i). If group2 non-empty: `(setname=g1, vol=int(g2), blocks=int(g3))`. Else base: `setname = splitext(name)[0].strip()`, vol 0; blocks = count of occurrences of `PAR 2.0\0RecvSlic` in the file (64k chunks, overlap-safe); single-number `.vol-01.par2`: setname g1, vol=g3, blocks fall back to `size // (blocksize+68)`.
- `is_par2_file`: first 8 bytes == `PAR2\0PKT`. `has_par2_in_filename`: `.par2` substring (ci).
- Set identity: filename base; if a second distinct pack arrives with an existing setname, key by `set_id` (object.py:713).
- Multi-par2: `handle_par2` (object.py:696): parse, add pack, move vol files (blocks>0, same setname ci) to `extrapars[set]` (postponed) when `repair` and not (`enable_all_par` and not `enable_par_cleanup`); sorted by block count. Obfuscated par2 (ext != .par2) is renamed to `<setname>.par2` (unique).
- Broken par2 with repair on: `promote_par2` moves next vol of the set to front of download.
### 2.4 Rename of obfuscated files via par2
1. During download: article 1 decoded -> `md5(first 16384 bytes)`; if matches a `md5of16k` entry -> filename replaced by par2 name (object.py:1565-1580). Else fallback to yEnc name if not `is_probably_obfuscated` and the nzf name has no `.par2`.
2. Quick-check (nu:1466-1548): per par2 file entry (sorted by name): name-match finished file: ok iff `nzf.crc32 == par2.filehash and size == filesize`; ignored ext (`quick_check_ext_ignore`) may mismatch/missing. Else if some unclaimed finished file has equal crc32+size -> `renamer(create_local_directories=True)` to par2 name (subdir `/` normalised), record rename. Missing non-ignored file -> fail. Renames persisted even on failure.
3. Full verify (C library): `extrafiles` = all non-.par2 files in the download dir not claimed by another set (if >1 set and files matching `setname*` >=2 only those) are scanned for blocks to find renamed/misnamed members (p2r:77-88).
4. Post-unpack, `recover_par2_names` (4.1) with 16k md5 on remaining `.par2` in output.
### 2.5 Verify/repair contract (`par2_repair` nu:1168, `par2_verify_and_repair` nu:1280)
Library needs (to reimplement in Rust): load base par2 (`load(volumes=False)`), then `load_more(paths)` for all other `.par2` in dir (excluding pending downloads, `parfile_paths` p2r:582). Params: extra scan files, base path, memory limit (`max(32MiB, min(RAM/4, RAM-512MiB-cache))`, 1GiB cap on 32-bit), threads (`par2_threads` or cpus-1), file threads.
Flow:
1. choose par file: first of `extrapars[set]` (completed ones first) existing on disk, else `(readd=False, result=True)` ("assume set already finished").
2. status `Quick Check`; `quick_check_set` OK -> `Repair: [set] Quick Check OK`, result True, skip to cleanup.
3. If not ok and `enable_all_par`: add every not-yet-completed extra par; if any added -> return `(readd=True, False)`.
4. Status Repairing; `joinables = build_filelists(check_rar=False)[0]`.
5. Session: new (`open()`): result codes `MEMORY_ERROR/LOGIC_ERROR` -> `fail`. Other non-SUCCESS (bad par2) -> `Invalid par2 files or invalid PAR2 parameters, cannot verify or repair`; try smallest not-completed extra par (min blocks) -> re-add; else fail_msg+`Repair:` info + status Failed. Resume: `add_parfiles` newly downloaded, error -> `Repairing failed, <err>`.
6. If not yet verified: `truncate_to_par2_sizes()` (files longer than par2 size are cut unless any article data lies beyond), `apply_known_blocks()` (par2_quick_verify: articles' CRCs mark blocks known good/bad so those aren't re-read), `verify()`. Verify results SUCCESS / REPAIR_POSSIBLE / REPAIR_NOT_POSSIBLE. Messages: `[set] Verified in <t>, all files correct` or `[set] Verified in <t>, repair is required`.
7. `if not repair_possible`: `needed = max(0, missing_block_count - recovery_block_count)`; `get_extra_blocks(set, needed)` (queues smallest vol files of this and similar sets (difflib ratio > 0.85) until >= needed; returns 0 if total available < needed) -> if added: status Fetching, action `Fetching %s blocks...`, return readd. Else FAIL: `Repair failed, not enough repair blocks (%s short)`, status Failed.
   **Blocks needed rule**: recovery blocks >= missing source blocks (blocks of damaged/missing files, counting damaged blocks only). Any N recovery blocks fix any N missing blocks.
8. `files_used(joinables)` (before repair), then `repair()`: writes status `Repairing`, progress `Repairing: NN%`, then verifying-repair stage. SUCCESS -> `[set] Repaired in <t>`; renames recorded (`new->old` relative); repaired targets added to `par2_rewritten`. Failure code `RECOVERY_UNSOLVABLE` and can fetch 1 more block -> `verified=False`, re-add. Otherwise `fail(result)`: msg `Repairing failed, Disk full` (FILE_CREATE_FAILED/FILE_WRITE_FAILED) / `Repairing failed, Out of memory` / `Repairing failed, <library message>` / `Repairing failed, <result.name>`; fail_msg, `Repair:` info, Status Failed.
9. Cleanup if `enable_par_cleanup` (default T) (nu:1235-1275): delete `*.1` files newly created, `<set>.par2`, `<set>.PAR2`, the used par file, all par files of the set (`setpars`), used joinables (+ all joinables whose filename starts with the set name of a used joinable), extra files par2 took blocks from that aren't part of the set / other sets. Not done on failure.
10. Exceptions: `fail_msg="Repairing failed, <e>"`, return `(readd, result)`.
### 2.6 Joined files (`.001`)
- `SPLITFILE_RE = \.(\d\d\d?\d$)` (3 or 4 digits at end) and not a RAR (by magic) = joinable (fs:587,628). Passed to par2 as scan files, so par2 can rebuild a whole file from splits. If par2 already produced `<head>` file, file_join just deletes the pieces (nu:481-487).
### 2.7 When repair impossible
No blocks available -> set result False: status Failed, fail_msg `Repair failed, not enough repair blocks (N short)`, `par_error=True`. With `safe_postproc` (default) `all_ok` becomes False so unpack and move are skipped (pp:497); the files stay in the incomplete dir, a Failed history row is written, and `try_alt_nzb` runs. With `safe_postproc=False` unpack/move still run. Deobfuscation and renaming of the complete dir do not run.

---------------------------------------------------------------------------------------------------------------------
## 3. Unpacking

### 3.1 File classification (`build_filelists`, fs:594-647)
Regex (all case-insens): `RAR_RE=\.(part\d*\.rar|rar|r\d\d|s\d\d|t\d\d|u\d\d|v\d\d|\d\d\d?\d)$`, `RAR_FIRST_VOLUME_RE=^(part0*1\.rar|rar)$`, `SPLITFILE_RE=\.(\d\d\d?\d$)`, `SEVENZIP_RE=\.(zip|7z)$`, `SEVENMULTI_RE=\.7z\.\d+$`, `TS_RE=\.(\d+)\.(ts$)`, `TAR_RE=\.(tar$)`.
Order per file: 7z/zip (or 7z.NNN) -> sevens; elif SPLITFILE and not `is_rarfile(magic)` -> joinables; elif RAR_RE -> rars; elif TS_RE -> ts; elif TAR_RE -> tars. Files scanned: workdir non-recursive + `nzo.sub_directories()` (par2-created subfolders), `listdir_full` ignores dirs matching `@eaDir,.appleDouble,.DS_Store` and files `._*`. If `workdir_complete` has files it is scanned instead of workdir (unless `check_both`).
### 3.2 `unpacker` (nu:290-406)
- depth > 2 -> `Unpack: Unpack nesting too deep [<name>]`, returns `(False, [])`.
- depth 1: wait for DirectUnpacker.
- Order each pass: filejoin (`enable_filejoin`) -> unrar (`enable_unrar`) -> 7zip/zip (`enable_7zip` and binary) -> ts join (`enable_tsjoin`) -> tar (`enable_tar`). Each only on files not seen in the previous pass. Note `error` is OVERWRITTEN by each later step (last step run wins).
- Recurse (`rerun = error in (False, 0)`) if `enable_recursive` (default T) or new ts/joins or force_rerun; also rerun on retry (`nzo.reuse`) when complete dir already has archives; no rerun on Windows if path > 256. force_rerun: depth 1, `nzo.delete`, and archives remain in workdir. Recursion scans complete dir (`workdir_complete`), plus workdir if `delete`.
- Return `(error, newfiles)`. Error codes: `0/False` OK, `1` generic, `2` wrong password, `3` CRC/corrupt/unusable.
### 3.3 RAR sets (`rar_unpack`, nu:553-660)
- Set name = `setname_from_path(rar)` with trailing `.partNN` removed (RAR_V3_RE `\.(?P<ext>part\d*)$`). Sort members with `rar_sort`: `.rar` first, otherwise lexical (nu:1451). First = entry volume.
- Extraction path: complete dir if the rar is inside download_path, else the rar's own dir (recursive unpack).
- If DirectUnpacker already completed the set (NFC-compare names) use its extracted file list and skip unrar.
- Exceptions: `fail=1`, `fail_msg="Unpacking failed, <e>"`, `Unpack: [<final_name>] Error "<e>" while unpacking RAR files`.
- Failure ignored (fail=0, files left alone): recursive unpack (`rarpath.startswith(workdir_complete)`); set name ends `.1` or `.2` (duplicate sets).
- Delete when `success and nzo.delete and newfiles`: each volume (+ `<vol>.1`) removed; `Deleting %s failed!` warning on error.
### 3.4 Passwords (`get_all_passwords`, misc:1259)
Order: `correct_password` (known good); `nzo.password` (user, stripped); NZB meta `password` list + `nzo_info.password`; lines from `password_file` (strip; empty lines dropped; >30 warns). If user password set: append `""` at end (retry without). Else if no passwords or `nzo.encrypted < 1`: insert `""` first. De-duplicated, order kept. Password in job names: `scan_password` (misc:1990): `name/password`, `name / password`, `name password=x`, `name{{x}}`.
- `rar_extract` loops passwords until `fail != 2`. For each non-empty: `Unpack: [set] Trying unrar with password "<pw>"`. 7z: `Trying 7zip with password "<pw>"`.
### 3.5 unrar invocation (`rar_extract_core`, nu:695-941)
Command (not RAR_PROBLEM, i.e. unrar >= 5.50, or macOS/Windows):
`unrar <x|e> -idp -scf <-o+|-o-> <-o+|-or> -ai <-p<pw>|-p-> <first.rar> <extraction_dir>`
- action `e` if `one_folder or flat_unpack` else `x`. overwrite: `overwrite_files` ? `-o+ -o+` : `-o- -or` (no-overwrite, auto-rename).
- `ignore_unrar_dates` inserts `-tsm-` at index 3; `unrar_parameters` tokens inserted before the last two args (only `-mlp` valid; Windows `-om`, `-ri`).
- RAR_PROBLEM (old/non-original unrar, < 5.50): `unrar <action> -idp <overwrite> <pw> <rar> <dir>` only.
- Run with `nice`/`ionice` prefixes (config `nice`,`ionice`), stderr merged into stdout, stdin PIPE. Output read char by char, split at space/newline.
Line parsing (in this precedence), failing lines kill the process (`terminate`, 10s then `kill`; `kill` directly if requires_kill) and return `(fail, [], [])`:
| Line test | fail | fail_msg / `Unpack:[set]` text |
|---|---|---|
| startswith `Extracting from` | - | collect volume name; action `NN/MM <time left>` |
| contains `recovery volumes found` | - | enter recovery (ignore "Cannot find volume") |
| startswith `Reconstruct` | - | leave recovery |
| startswith `Cannot find volume` (not in recovery) | 1 | `Unpacking failed, unable to find <filename(line[19:])>` |
| endswith `- CRC failed` | 2 | `Unpacking failed, CRC error` (old unrar = wrong pw) |
| startswith `File too large` | 1 | `Unpacking failed, file too large for filesystem (FAT?)` |
| startswith `Write error` | 1 | `Unpacking failed, write error or disk is full? <line[11:]>` |
| startswith `There is not enough space on the disk` | 1 + kill | `Unpacking failed, disk full` |
| startswith `Cannot create` | see below | |
| startswith `ERROR: ` | 1 | the line verbatim |
| contains `The specified password is incorrect` / `Incorrect password` / (`ncrypted file` and (`CRC failed` or `Checksum error`)) | 2 | `Unpacking failed, archive requires a password` |
| contains `is not RAR archive` | 3 | `Unusable RAR file` |
| contains `checksum error` or `Unexpected end of archive` | 3 | `Corrupt RAR file` |
| regex `^(Extracting|Creating|...)\s+(.*?)\s+OK\s*$` | - | add `real_path(extract_dir, name)`; with flat_unpack only the basename |
| (partial line) endswith `[R]etry, [A]bort ` | 1 | `Unpacking failed, write error or disk is full? <line>`; write `A\n` to stdin |
`Cannot create`: read next line; if it starts `Invalid argument` or `The filename, directory name, or volume label syntax`, read one more; if that starts `WARNING: Attempting to correct` continue (unrar fixes the name). Otherwise fail=1 with `Unpacking failed, write error or disk is full? <line>` and kill.
Success: `Unpack: [set] Unpacked N files/folders in <time>`; volume list via `rar_volumelist` (rarfile parse, merged with printed volumes). `fail_msg` set on every failure line via `nzo.fail_msg`.
Note: "...ncrypted file" line variants documented in nu:877-881 (unrar 3.x/4.x/5.x).
### 3.6 7z / zip (`unseven`, `seven_extract_core`, nu:947-1079)
- Sets: `.7z.NNN` multi-volume sets grouped by removing `.NNN`; sort so `.001` first; extraction dir like rar.
- Command: `7zz <x|e> -y <-aoa|-aou> <-ssc- (win/mac) | -ssc> <-p<pw>|-p> -o<dir> <archive>`; overwrite_files -> `-aoa` else `-aou` (auto-rename). `new_files = symmetric difference of dir listing before/after`.
- ret>0: output contains `Data Error in encrypted file. Wrong password?` -> fail 2 `Unpacking failed, archive requires a password` (ret stays >1... treated as 2 only through ret value; note ret from 7z is 2 for fatal so `fail != 2` is the password retry trigger); `Disk full.` or `No space left on device` -> ret=1 `Unpacking failed, write error or disk is full?`; `ERROR: CRC Failed` -> ret=1 `Unpacking failed, CRC error`; else `Unpacking failed, see logfile`. Sets `nzo.fail_msg` and `nzo.status=Failed` (NO `Unpack:` stage line on failure; only fail_msg).
- Success `Unpack: [set] Unpacked N files/folders in <time>`. On success and `delete`, originals removed (`Deleting %s failed!`).
- Rust note: password retry only works if a wrong password maps to the same code as 7z's exit code 2. Implement as an explicit enum.
### 3.7 TAR (nu:1085-1162)
Python >= 3.12 `tarfile.extractall(filter=...)`: only regular files and dirs; data_filter (no abs paths, no traversal); strip suid/sgid/x bits from regular files; `one_folder` flattens; no-overwrite renames to unique; outside-path skipped. Errors -> `Unpacking failed, <e>`; `Unpack: [<tar_path>] ...`. Delete originals if all ok and `delete`.
### 3.8 File join and TS join (nu:412-547)
- `.NNN` joinables: group by `splitext(path)[0]`; for `.ts`: `TS_RE` match `name.<N>.ts` -> head `name.ts`. Sort set lexically. If head already exists: delete pieces if `delete` and continue. Sets < 2 files skipped. Output to complete dir (path with download_path replaced), refuses outside-root/link targets. Concatenate (24 MiB buffer), delete pieces if `delete`; remove `*.1`. `seq_error` if first number > 1 or numbers not consecutive: `fail_msg="File join of <set> failed"`, `Filejoin: [set] Error "Incomplete sequence of joinable files" while joining files`, return `(True, [])`. Success `Filejoin: [<joinable_set>] Joined N files`. Exceptions: `fail_msg="File join of <e> failed"`.
### 3.9 RAR renamer (obfuscated rars, pp:1056-1185, utils/rarvolinfo.py)
Runs inside `parring` when no par error and (no rars OR any rar-name set lacking first volume). Status Verifying, `Repair: Trying RAR renamer`. Scan top-level files of download dir that are rar by magic and not `.cbr`. `rarvolinfo.get_rar_extension`: RAR5 (`extract_version >= 50`): volume = `(main_volume_number or 0)+1`, ext `part%03d.rar`; RAR3/4: volume from end-of-archive block if MAIN_VOLUME flag else 1; NEWNUMBERING -> `part%02d.rar`; else vol1 `rar`, otherwise `r%02d` with `volnr-2`. File list per volume from headers; empty (header-encrypted) -> bail out. If just 1 volume-per-number (`numberofrarsets==1`) rename all to `<final_name>.<ext>`. Mixed sets: require volumes 1..max all present and non-increasing counts ("staircase"); name sets `A--<final_name>`, `B--...` by volume-1 files; link vol n -> n+1 where last filename in vol n == first filename in vol n+1; rename `<setname>.<ext>` unique.
### 3.10 Delete-after-unpack summary
Only when `nzo.delete` (pp 3): rar volumes (+`.1`), 7z/zip volumes, tars, joinables (+`.1`), leftover non-archives get moved (not deleted) to the complete dir, then cleanup list applies. Upon success the job dir (`purge_data(delete_all_data=all_ok)`) is removed regardless.
### 3.11 DirectUnpack (directunpacker.py) - summary
Starts unrar while downloading; requires `enable_unrar`, `direct_unpack`, `unpack` flag, no `first_articles`/`bad_articles`, not RAR_PROBLEM. Set/volume from `RAR_NR=(.*?)(\.part(\d*).rar|\.r(\d*))$` (`.rNN` -> vol NN+2; bare `.rar` -> vol 1; `.partNN.rar` -> NN). Command `unrar <x|e> -vp -idp -scf -o+ -ai <-p..> <first> <dir>` (note `-vp` = prompt per volume, answered with `C\n`; waits for next volume file to be `assembled`). Abort triggers (substring in line): `ERROR: `, `Cannot create`, `in the encrypted file`, `CRC failed`, `checksum failed`, `not enough space on the disk`, `password is incorrect`, `Incorrect password`, `Write error`, `checksum error`, `Cannot open`, `start extraction from a previous volume`, `Unexpected end of archive`; abort sends `Q\n`, kills, removes the extraction output, and clears success sets (PP then does a normal unpack). `All OK` line = set done. Fast queue ordering in PP: jobs with success sets go first, max 3 consecutive (pp:108,334). Test: 100MB/s disk speed to auto-enable (du:564). Optional for a first Rust version.

---------------------------------------------------------------------------------------------------------------------
## 4. Deobfuscation

### 4.1 `recover_par2_names` (deo:85, `decode_par2` deo:48)
Only when `delete` (pp3) and `process_unpacked_par2`. Among output files ending `.par2` (case-sensitive `endswith(".par2")`): require par2 magic; parse; for every FILE in the par2's directory (non-recursive) read first 16384 bytes, md5; if in map and `filename != mapped name`: new path = dir/mappedname, unique-ified (`get_unique_filename`), `renamer(create_local_directories=True)` (traversal -> skipped); added to list. Returns refreshed list of existing files.
### 4.2 `deobfuscate` (deo:197-316)
Input list of files (dedupe, existing only), `usefulname = nzo.final_name`.
1. If ANY file path contains `/video_ts/`, `/audio_ts/`, `/bdmv/` (case-insens, separator-wrapped): set `Deobfuscate: Deobfuscate skipped due to DVD/Bluray directories`, return unchanged.
2. Extension fix: for each file: `has_popular_extension` (ext in ALL_EXT = POPULAR_EXT + DOWNLOAD_EXT + user `ext_rename_ignore`, lists in `utils/file_extension.py:14-257`, or ext matches RAR_RE) -> keep. Else `what_is_most_likely_extension`: try read first 200 chars as UTF-8 text (lowercased): contains `!doctype nzb public` or `<nzb xmlns=` -> `.nzb`, else `.txt`; on UnicodeDecodeError use magic-bytes lib (puremagic) candidates: first candidate that is in ALL_EXT, else the first candidate, else none. Append the extension to the FULL existing name (`file.xyz` -> `file.xyz.png`), unique-ified. Info `Deobfuscate: Deobfuscate corrected the extension of %d file(s)`.
3. `get_biggest_file`: sort by size desc; if `size0 / size1 > 3` -> biggest; exactly 1 file -> it; else none. (Ratio computed only if >=2 files; size1==0 -> exception -> treated as 1 file check: falls to `len==1` else None.) Need none -> return.
4. Skip if biggest ext (lowercased) in `.vob .rar .par2 .mts .m2ts .cpi .clpi .mpl .mpls .bdm .bdmv`; skip if not `is_probably_obfuscated(biggest)`.
5. Rename biggest to `<dir>/<usefulname><ext>` (unique). Then for each other file whose full path startswith `splitext(biggest)[0]` (old base path, e.g. `/d/myiso`): `new = <dir>/<usefulname><remaining ending>` (e.g. `-sample.iso`, `.dut.srt`) unique-ified. Info `Deobfuscate: Deobfuscate renamed %d file(s)` (counts all).
### 4.3 `is_probably_obfuscated(name)` (deo:109-172)
`base = splitext(basename)[0]`. Evaluate in order:
1. `^[a-f0-9]{32}$` -> True
2. `^[a-f0-9.]{40,}$` -> True
3. contains `[a-f0-9]{30}` AND >=2 matches of `\[\w+\]` -> True
4. starts with `abc.xyz` -> True
5. counts: decimals (`str.isnumeric`), upper, lower, spacesdots (`space . _`).
   - upper>=2 and lower>=2 and spacesdots>=1 -> False
   - spacesdots>=3 -> False
   - upper+lower>=4 and decimals>=4 and spacesdots>=1 -> False
   - first char upper and lower>2 and upper/lower <= 0.25 -> False
6. default True. (Unicode-aware isupper/islower.)
### 4.4 `deobfuscate_subtitles` (deo:325)
If any `.srt` (case-sensitive `endswith(".srt")`) and a clearly biggest file exists: for each srt whose path-without-ext does NOT start with biggest's path-without-ext: new name `<biggest_without_ext>.<srt filename>` (unique). Info `Deobfuscate: Deobfuscate renamed %d subtitle file(s)`.

---------------------------------------------------------------------------------------------------------------------
## 5. Sorting (sorting.py)

### 5.1 Sorter config (config.py:651)
Fields per sorter section `[[name]]`: `order` (int 0-100), `min_size` (str, default `"50M"`, parsed by `from_units`), `multipart_label` (str), `sort_string` (str), `sort_cats` (list of category names), `sort_type` (list of ints; 0 all,1 tv,2 date,3 movie,4 unknown; `GUESSIT_SORT_TYPES` constants:189), `is_active` (bool). Global `enable_season_sorting` (default T).
### 5.2 Matching (sort:104-174)
Iterate sorters ordered by `order`. Candidate if `is_active`, `sort_string` non-empty, `sort_cats` non-empty and the job cat (ci) in it (or `force`). Guess once. Job `type`: guessit `episode` -> `date` if guess has `date` else `tv`; else guessit type (`movie`, or our `unknown`). If sorter `sort_type` non-empty and neither the job type nor `all`(0) is in it -> next sorter. First match wins. `rename_limit = from_units(min_size)`.
Season pack: type tv, `enable_season_sorting`, guess has a single (non-list) `season`, and episode absent OR a list.
### 5.3 Tokens (`construct_path` sort:287-427). Substitution is positional, first matching key in list order wins; `%ext` is never matched by `%e`.
| Token(s) | Value |
|---|---|
| `%title`, `%t`, `%sN` | title (as-is) |
| `%.title`, `%.t`, `%s.N` | title with dots |
| `%_title`, `%_t`, `%s_N` | title with underscores |
| `%sn` / `%s.n` / `%s_n` | title-cased title (spaces / dots / underscores) |
| `%dn` | original job name |
| `%r` | guess `screen_size` |
| `%year`, `%y` | year (nzo meta `year` sanitized, else guess year, else date year) |
| `%decade` | `year[2:3]+"0"` (e.g. 1984 -> `80`, 2023 -> `20`); `%0decade` = `year[:3]+"0"` (`1980`) |
| `%en`, `%e.n`, `%e_n` | episode title (meta `episodename` else guess `episode_title`; strip `- _.`; if it has `.` and no space dots->spaces; `_`->space) spaces/dots/underscores |
| `%desc` | = `%en` only for type `date` with an ep name; else removed |
| `%s` / `%0s` | season number / zero-padded to 2 (multi: `1-2`, `01-02`) |
| `%m` `%0m` / `%d` `%0d` | month / day from guess date (and zero-padded) |
| `%GI<prop>`, `%G.I<prop>`, `%G_I<prop>` | any guessit property; list -> `-`-joined; spacer replaces spaces by `.`/`_`; missing -> "" |
| `%e` `%0e` `%GI<episode>` | episode number(s) like season; evaluated LAST |
| `%fn` | original filename without extension (file level; also kept literal in dir part and replaced in eval) |
| `%ext` | original extension without dot (file-level) |
| `%1` | multipart index (only in `_rename_sequential`) |
Note: `%t` etc. must come after `%title` in list (prefix problem) - preserve the mapping order exactly; unknown `%x` stays verbatim.
Title: nzo `propername` meta (sanitised) else guess title else jobname (`.`,`_`->space, strip whitespace `._-`). Titlecase variants (`%sn`...): `str.title()`, `'S`->`'s`, words `the of and at vs a an but nor for on so yet with` lowercased (word-bounded), `III II IV` uppercase, first letter capitalised; guess `country` appended `" CC"`. Dots form: `" - "`->`-`, space/`_`/`(`/`)`->`.`, collapse `..`, rstrip `.`. Underscore form: space/`.`->`_`, collapse, rstrip `_`.
Post-processing of the string (sort:405-427): `REPLACE_AFTER = {"()":"", "..":".", "__":"_", "  ":" ", " .%ext":".%ext"}` applied in dict order (single pass each); then lowercase `{...}` groups (strip remaining braces); strip whitespace and `_` per path element (plus `.` on Windows), drop empty/`.`/`..` elements; if string ends in file marker split off `filename_set`; remove accidental leading `/` unless sort string had one; normpath.
`ends_in_file`: regex `\.%ext}?$` or `%fn}?$` (ci). If the sort string ends with `.%ext` it is stripped. Otherwise no file renaming (`rename_files` False).
### 5.4 Guessing (`guess_what`, sort:674-736) - uses the Python `guessit` library
Features used: type (episode/movie), title, year, season, episode (int or list), episode_title, date, screen_size, video_codec, audio_codec, release_group, country, other (`Proper`), website, container, color_depth, any `%GI<prop>` property. Options: `excludes=["part"]`, `date_year_first=True`, `expected_title=[]`. Steps: strip password (`scan_password`); prefix `FIX` if name starts with a digit (strip from title after); anime-style number in `episode_title` with a season -> episode; force `season=1` for episode without date; type movie -> `unknown` if (title with whitespace/`_.-()[]{}` removed == name stripped likewise) or release_group has whitespace/punctuation or none of year/screen_size/video_codec present or (URL ending .nzb with container nzb). A Rust port needs a guessit-equivalent (e.g. a port of its regex rules); fidelity is the biggest risk.
`Sorter.is_proper()`: guess `other` contains `Proper` (guessit also reports Real/Repack there).
### 5.5 Where applied
- Pre-extraction: `get_complete_directory` (pp:773): category dir (`dir`, fallback to Default `*` category dir; trailing `*` = no job subfolder) joined to `complete_dir`; if sorter active the directory = `Sorter.get_final_path()` = `join(complete_dir, constructed path)` and job dir creation forced; result sanitized (`sanitize_and_trim_path`).
- Security (pp:817-828): complete dir must not be inside program dir; with a non-absolute sort string the final dir must stay inside original path.
- Post-extraction (`Sorter.rename`, sort:533-606) - only if `all_ok`, sorter active, files exist:
  1. `rename_files` False -> `move_to_parent_directory` (move all job files from the job dir into its parent; skip if a `video_ts/audio_ts/bdmv` folder present; delete empty dirs).
  2. Filter files: not ext `.vob .bin`, exist, size >= `min_size`, not `is_sample` (6.5).
  3. none left -> move up. >1 files: if season pack -> `_rename_season_pack`: for each file run guessit on its name, get its episode(s), build name from `season_pack_setname` with `%e %0e %GI<episode> %fn %ext`, lowercase `{}`; also rename "similar" tracked files starting with the same stem; success -> move up. Then if `multipart_label` and `check_for_multiple` -> sequential: new name `filename_set + multipart_label` with `%1`=index, `%fn`, `%ext`; `rename_similar`; move up.
  4. Fallback: largest file renamed to `filename_set` (`%fn`,`%ext` substituted) + original ext (lowercased `{}`); skip if same path or the target already exists; `rename_similar` renames other tracked files of the job to `<filename_set><their ext>` (files with the same ext as the main only moved, not renamed), unique-ified. Finally move up into parent dir and remove empty dir.
`check_for_multiple` (sort:974): guessit on `"PREFIX " + name`; need `title` and a `cd` or `part` int; same title as first; first indicator found locks the indicator; keys unique; require >=2 and consecutive integers.
`eval_sort` preview (sort:929) for UI only.

---------------------------------------------------------------------------------------------------------------------
## 6. Cleanup

### 6.1 `cleanup_list` option (misc:1094, cfg:149, pp:1217)
List entries lowercased; pure extensions strip leading/trailing `.`/space. Match per file on its lowercase filename (path relative to complete dir for path patterns). Skip entries empty, containing `..`, or (on the `skip_nzb` pass) ending `nzb`. Types:
1. no `.`,`/`,`\`: extension `.entry` equals ext, or file without ext whose full name equals `.entry`.
2. has `.` no slash: `fnmatch(filename, entry)` (shell glob; invalid patterns = False).
3. has slash: `fnmatch(relative_path with / separators, entry)`.
Only tracked `newfiles` that are regular files are considered (not other jobs). Afterwards `remove_empty_parent_directories(base_dir, removed)`. Runs thrice: skip_nzb pass, post NZB-only check (incl. nzb), final (workdir_complete). Default list: empty (no cleanup).
### 6.2 Permissions (fs:748-800)
Non-Windows only. `permissions` option octal string (validated: nonzero; warns if < 700). `set_permissions(path, recursive=True)` after move: walk tree; if option set chmod each dir; for each file `removexbits`: mode = custom or current; mask out `S_ISUID|S_ISGID|S_IXUSR|S_IXGRP|S_IXOTH` (executable bits stripped from all files always); with custom perms chmod always (failures logged), without only if x/suid bits present (failures silent). New dirs get permissions via `create_all_dirs(apply_permissions=True)`.
### 6.3 Unwanted extensions (pp:1245, fs:105)
- `has_unwanted_extension`: ext without dot; if ext and list non-empty: mode 0 (blacklist) -> in list; mode 1 (whitelist) -> not in list; list entries may be wildcards or `re:` regex (whole-extension match, misc:370). Empty list: `bool(ext and mode)`. No extension is never unwanted in whitelist mode when list exists.
- Download-time (object.py:554): `action_on_unwanted_extensions` 1 = pause job (sets `unwanted_ext=1`), 2 = reject to history `Aborted, unwanted extension detected`.
- Post-unpack/post-deobfuscate (`remove_unwanted_files`): skipped if list empty or action==0 or `nzo.unwanted_ext == 2` (user override). Otherwise ALWAYS delete matching tracked files; `Unpack: Removed %s files with unwanted extensions`; action 2 -> job failed: `fail_msg="Aborted, unwanted extension detected"` (only if empty), result `job_result=-1`, dir becomes `_FAILED_`.
### 6.4 Folders (pp:808-856)
- Job folder = `get_unique_dir(complete/<final_name>)` (appends `.1`, `.2`... if exists) and created with permissions; optional marker file (`nomedia_marker` name) created inside, deleted on success.
- `folder_rename` (default T) and job dir created: work in `_UNPACK_<name>` (renamed immediately; unique-ified; if suffix added, final path gets the same `.N`). At end rename to final name; if failed rename to `_FAILED_<name>` (`_UNPACK_` replaced by `_FAILED_`, unique). `rename_and_collapse_folder` (pp:1394): if the unpack dir has exactly ONE entry that is a folder (not `video_ts/audio_ts/bdmv`), that subfolder becomes the final folder (collapse), original removed.
- `one_folder` (category dir ends with `*`): files extracted flat (`unrar e`, `7z e`) into category dir directly, no rename.
- `fix_unix_encoding`, `sanitize_files` and `renamer` sanitise: `sanitize_filename` (fs:224): NFC; illegal `\0 /` (+ `\ / < > ? * | " :` and ctrl chars on Windows or `sanitize_safe`; `:` on macOS) -> `_`; Windows device names replaced; max 245 bytes (ext capped 20), `.par2` ext forced lowercase; empty -> `unknown`. `sanitize_foldername` (fs:298): same plus `:"` illegal always, max `max_foldername_length` (default `DEF_FOLDER_MAX`), strip trailing dots/spaces.
- `get_unique_filename`: `name.N.ext` N=1.. while exists.
- `move_to_path`: unique-ify unless `overwrite_files`; refuses outside root; rename else copy+delete; on failure error `Failed moving %s to %s`.
### 6.5 Samples (misc:108,1317; pp:1363)
`RE_SAMPLE = ((^|[\W_])(sample|proof))` ci on FILENAME. `is_sample`: no match -> False; archives/NZB (`.zip .rar .7z .nzb .gz .bz2`) -> True; real file: media duration (hachoir) -> sample iff duration <= 120 s; unknown duration -> True. `ignore_samples` (default F): `remove_samples(workdir_complete)`: walk, collect samples; delete only if `len(samples) < total files` (else `Skipping sample-removal, false-positive`); remove emptied dirs. Also par sets whose name looks like a sample are not verified (pp:884).

---------------------------------------------------------------------------------------------------------------------
## 7. User scripts

### 7.1 Post-processing script (`external_processing`, nu:194-240)
Script resolved by `make_script_path(nzo.script)` in `script_dir`: ignores `None`/`Default`; must be in `list_scripts` (executable x-bit user, or `.py`, not dotfile; Windows by PATHEXT). `.py` without shebang is run with the interpreter (needs x-bit); Windows `python.exe`. Run via nice/ionice prefixes with env below, stdout+stderr merged (text, utf8, errors replace), NO positional arguments (legacy args removed - the script gets NO argv). Output read line by line (stripped) and shown in history action line; joined with `\n`. Exit code = return code. Spawn failure -> output `Cannot run script <path>\r\n`, ret -1. Python scripts get `SAB_PYTHONUNBUFFERED=True`.
Process cwd: inherited (not set). Environment = copy of `os.environ` plus:
From NZO (`ENV_NZO_FIELDS`, `SAB_`+UPPER; None -> "", bool -> "1"/"0", else `str()`): `bytes, bytes_downloaded, bytes_tried, cat, correct_password, duplicate, duplicate_key, encrypted, fail_msg, filename, final_name, group, nzo_id, oversized, password, pp, priority, repair, script, status, unpack, unwanted_ext, url`.
Extra: `SAB_FAILURE_URL`, `SAB_COMPLETE_DIR` (clipped, workdir_complete after sorting), `SAB_PP_STATUS` (job_result: 0 ok, 1 par fail, 2 unpack fail, 3 both, -1 empty/unwanted), `SAB_DOWNLOAD_TIME`, `SAB_AVG_BPS`, `SAB_AGE`, `SAB_ORIG_NZB_GZ` (first `*.gz` in admin dir or ""), `SAB_FILES` (JSON array, sorted, of paths relative to complete_dir), `SAB_PROGRAM_DIR`, `SAB_API_KEY`, `SAB_API_URL` (`<browser_url>/api`), `SAB_RAR_COMMAND`, `SAB_7ZIP_COMMAND`, `SAB_VERSION`. macOS: PYTHONPATH/PYTHONHOME removed.
Result handling (pp:641-663): status `Running`, action `Running script: <name>`, `Script: Running user script <name>` (unique line). `script_line = get_last_line(output)`: strip HTML tags (`<[^>\n]*>?` -> space), last non-empty line, if >=150 chars cut to 147 + `...`. Nonzero exit: `Exit(<code>): <line> ` (trailing space) or `Script exit code is <code>` if no line. Zero exit and no line: `Ran <script>`. `Script:` stage = that line (unique). `script_can_fail` (default F) and ret != 0 -> `script_error`, `all_ok=False`, `fail_msg = script_line`. Script output compressed and stored (history `script_log`, `script_line`).
### 7.2 Queue-end script
`end_queue_script` run with `create_env()` only (no nzo fields) via `run_script` when queue empties (pp:1199).
### 7.3 Pre-queue script (`pre_queue`, nu:1744-1803)
Run before a job is queued, no argv, same env mechanism with extra fields: `SAB_GROUPS` (space joined), `SAB_TITLE`, `SAB_SEASON`, `SAB_EPISODE`, `SAB_EPISODE_NAME`, `SAB_IS_PROPER`, `SAB_RESOLUTION`, `SAB_DECADE`, `SAB_YEAR`, `SAB_MONTH`, `SAB_DAY`, `SAB_JOB_TYPE` (tv/date/movie/unknown) from `BasicAnalyzer(final_name)`, plus the NZO fields above (the NZO is the incoming job; `SAB_FINAL_NAME` etc.).
Default values `[1, final_name_with_password, pp, cat, script, priority, None]`. If exit code 0: output lines (strip spaces, `'`, `"`) map to indices 0..6 by line number: 0 accept (int: <1 refuse, 1 accept, 2 accept-and-fail), 1 name, 2 pp, 3 category, 4 script, 5 priority, 6 (unused/group). Empty line keeps default, except when a category line (index 3) is non-empty then empty lines at indices 2,4,5 become `""` (so category defaults apply). Nonzero exit or spawn failure: defaults used (accept).

---------------------------------------------------------------------------------------------------------------------
## 8. History stage_log and fail_message

### 8.1 Format
`nzo.unpack_info: dict[stage -> list[str]]`. `set_unpack_info(key,msg,setname,unique)`: msg `str()`, prefix `"[setname] "` if setname; unique replaces the list, else appends. DB `stage_log` column (database.py:809-813): each stage `"<Stage>:::<line1>;<line2>"`, stages joined by `"\r\n"`. Parse: split on `\r\n`, then `:::`, then `;` (so `;` or `:::` in a line corrupts parsing). Sort by `STAGES` order (constants:132): `RSS 0, Source 1, Download 2, Servers 3, Repair 4, Filejoin 5, Unpack 6, Deobfuscate 7, Script 8` (others 100). API emits `{"name","actions":[...]}`. History row also stores: completed(ts), name, nzb_name, category, pp letter, script, report (`future` for URL fetch), url, status, nzo_id, storage (final dir), path (incomplete dir), script_log (zlib), script_line, download_time, postproc_time, stage_log, downloaded bytes, fail_message, url_info, bytes, duplicate_key, md5sum, password (`correct_password`), time_added.
### 8.2 Stage lines emitted (verbatim templates)
Repair: `[%s] No par2 sets`; `Trying SFV verification` ([set]); `Verified successfully using SFV files`; `Some files failed to verify against "%s"`; `Trying RAR-based verification`; `[%s] RAR-based verification failed: Passworded|<err>`; `RAR files verified successfully`; `Trying RAR renamer`; `[%s] Quick Check OK`; `[%s] Verified in %s, all files correct`; `[%s] Verified in %s, repair is required`; `[%s] Repaired in %s`; `Invalid par2 files or invalid PAR2 parameters, cannot verify or repair`; `Repair failed, not enough repair blocks (%s short)`; `Repairing failed, %s`.
Download: `Download failed - Not on your server(s) - https://sabnzbd.org/not-complete`; `Download might fail, only %s of required %s available - https://sabnzbd.org/not-complete`; `Sent %s to queue`. (Servers/RSS/Source lines produced at queue time: object.py:1384-1421.)
Filejoin: `[%s] Joined %s files`; `[%s] Error "Incomplete sequence of joinable files" while joining files`.
Unpack: `Trying unrar with password "%s"` / `Trying 7zip with password "%s"`; `Unpacked %s files/folders in %s`; `Unpack nesting too deep [%s]`; `Removed %s files with unwanted extensions`; `Failed moving %s to %s`; `Failed to move files`; `[%s] Error "%s" while unpacking RAR files`; the unrar failure messages in 3.5; `Direct Unpack - Unpacked ...`.
Deobfuscate: `Deobfuscate skipped due to DVD/Bluray directories`; `Deobfuscate corrected the extension of %d file(s)`; `Deobfuscate renamed %d file(s)`; `Deobfuscate renamed %d subtitle file(s)`.
Script: `Running user script <name>` then final line (see 7.1).
### 8.3 fail_message strings (`nzo.fail_msg`, only kept when final status Failed; cleared to "" on success pp:754)
`Download failed - Not on your server(s) - https://sabnzbd.org/not-complete` (also precheck variant); `Aborted, unwanted extension detected`; `RAR files failed to verify`; `Some files failed to verify against "<sfvs>"`; `Invalid par2 files or invalid PAR2 parameters, cannot verify or repair`; `Repair failed, not enough repair blocks (N short)`; `Repairing failed, <reason>` (Disk full / Out of memory / library message / result name); `Unpacking failed, unable to find <file>`; `Unpacking failed, CRC error`; `Unpacking failed, file too large for filesystem (FAT?)`; `Unpacking failed, write error or disk is full? <detail>`; `Unpacking failed, disk full`; `Unpacking failed, archive requires a password`; `Unusable RAR file`; `Corrupt RAR file`; `Unpacking failed, <exception|see logfile>`; `File join of <set> failed`; `Failed to move files`; `Post-processing was aborted`; script line (when `script_can_fail`); error from unrar `ERROR: ...` verbatim. Note last writer wins; `Unpack` stage line may differ from fail_msg (7z only sets fail_msg).
### 8.4 Notifications / email triggers
`send_notification(title, msg, type, cat, actions)`: sent at start (`pp`, title `Post-processing`), at end (`complete` title `Download Completed` with `open_folder` action = pre-`one_file_or_folder` workdir; or `failed` title `Download Failed`), exception path (`failed`), queue empty (`queue_done`, title `SABnzbd`, msg `Queue finished`, action `open_complete`). Backends (notifier.py:161): macOS center, Windows, Prowl, Pushover, Pushbullet, Apprise, custom script, etc., each filtered by per-class enable and per-category lists (`check_classes`, `check_cat`). Types: startup, pause_resume, download, pp, complete, failed, warning, error, disk_full, quota, queue_done, new_login, other (notifier:85). Email: `emailer.endjob(name,cat,status,path,bytes,fail_msg,stages,script,script_output,script_ret)` (emailer:202): stages dict (with an extra `fail` stage first if failed and fail_msg), size `to_units`, end time; gated by `email_endjob` 0/1/2 and per-category email list.

---------------------------------------------------------------------------------------------------------------------
## 9. Config options consulted (defaults, cfg.py)
`enable_unrar T, enable_7zip T, enable_filejoin T, enable_tsjoin T, enable_tar T, enable_recursive T, flat_unpack F, overwrite_files F, ignore_unrar_dates F, unrar_parameters "", safe_postproc T, folder_rename T, ignore_samples F, deobfuscate_final_filenames T, process_unpacked_par2 T, enable_par_cleanup T, enable_all_par F, par2_quick_verify T, par2_threads 0, par2_file_threads 0, sfv_check T, quick_check_ext_ignore [nfo,sfv,srr], cleanup_list [], unwanted_extensions [], unwanted_extensions_mode 0, action_on_unwanted_extensions 0, ext_rename_ignore [], permissions "", script_can_fail F, email_endjob 0, marker_file(nomedia_marker) "", password_file "", direct_unpack F, direct_unpack_threads 3, direct_write T, new_nzb_on_failure F, req_completion_rate 100.2, sanitize_safe F, enable_season_sorting T, pause_on_post_processing F, nice "", ionice "", pre_script None, end_queue_script None, max_foldername_length DEF_FOLDER_MAX, DEF_SORTER_RENAME_SIZE 50M`. Constants: `REC_RAR_VERSION=550`, `MAX_FAST_JOB_COUNT=3`, `DEF_FILE_MAX=245`, `IGNORED_MOVIE_FOLDERS=(video_ts,audio_ts,bdmv)`, `IGNORED_FILES_AND_FOLDERS=(@eaDir,.appleDouble,.DS_Store)`.

## 10. Rust implementation notes
- Native par2: parser + quick-check CRC logic in 2.1-2.5 is fully specified; the verify (per-block MD5+CRC32 over file with sliding window to find shifted/misnamed blocks, as par2cmdline does) and Reed-Solomon (GF(2^16), generator 0x1100B, constants per par2 spec: input slice i uses base `2^n` with n skipping multiples of 3, 5, 17, 257) must follow the PAR2 spec; sabnzbd's observable behaviour: RENAME detection by scanning extra files, truncation of oversized files, in-place repair, post-repair verification, cancel support, progress callbacks (`loading/verifying/repairing/verifying_repair`), error codes (`FILE_CREATE_FAILED`, `FILE_WRITE_FAILED`, `RECOVERY_UNSOLVABLE`, `MEMORY_ERROR`, `LOGIC_ERROR`).
- unrar must be shelled out; parse output exactly as 3.5 (read until space/newline to see `[R]etry, [A]bort ` prompts). Use `rarfile`-equivalent header parsing for volume number/ext (3.9), encrypted-header detection (`needs_password`), and `testrar` (`unrar t`).
- 7z/zip: Rust crates must emulate: password list retry, case rules, overwrite = auto-rename (`-aou`) vs overwrite, flat extraction, error mapping 3.6, and `.7z.001` multi-volume.
- Tests to port: tests/test_postproc.py, test_newsunpack.py, test_par2file.py, test_par2repair.py, test_deobfuscate_filenames.py, test_sorting.py (eval_sort table at 320-346, per-class cases 484-590, season packs 1042+), test_functional_sorting.py (season pack names `Sea.Sort.S01E0N.iso`, sequential `Movie_DVD_N.iso`, uniqueness `.1`).
