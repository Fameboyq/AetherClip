use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const UI_HTML: &str = include_str!("ui.html");

struct ClipState {
    buffer_dir: PathBuf,
    clips_dir: PathBuf,
    buffer_sec: u32,
    fps: u32,
}

fn timestamp_slug() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn probe_duration_sec(path: &Path) -> f64 {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().unwrap_or(10.0).max(1.0),
        Err(_) => 10.0,
    }
}

fn compress_for_discord(input: &Path, output: &Path, target_mb: f64) -> Result<String, String> {
    let dur = probe_duration_sec(input);
    let target_bytes = target_mb * 1024.0 * 1024.0 * 0.93;
    let total_kbps = (target_bytes * 8.0) / (dur * 1000.0);
    let audio_kbps = 96.0;
    let video_kbps = (total_kbps - audio_kbps).max(250.0) as u32;

    let passlog = env::temp_dir().join(format!("aetherclip_2pass_{}", timestamp_slug()));
    let null_sink = if cfg!(windows) { "NUL" } else { "/dev/null" };

    let status1 = Command::new("ffmpeg")
        .args(["-y", "-i"])
        .arg(input)
        .args([
            "-vf", "scale='min(1280,iw)':-2,format=yuv420p",
            "-c:v", "libx264",
            "-b:v", &format!("{video_kbps}k"),
            "-pass", "1",
            "-passlogfile",
        ])
        .arg(&passlog)
        .args(["-an", "-f", "mp4", null_sink])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("ffmpeg not found on PATH: {e}"))?;

    if !status1.success() {
        return Err("FFmpeg pass 1 failed".into());
    }

    let status2 = Command::new("ffmpeg")
        .args(["-y", "-i"])
        .arg(input)
        .args([
            "-vf", "scale='min(1280,iw)':-2,format=yuv420p",
            "-c:v", "libx264",
            "-b:v", &format!("{video_kbps}k"),
            "-pass", "2",
            "-passlogfile",
        ])
        .arg(&passlog)
        .args(["-c:a", "aac", "-b:a", "96k", "-movflags", "+faststart"])
        .arg(output)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("ffmpeg pass 2 error: {e}"))?;

    let _ = fs::remove_file(format!("{}-0.log", passlog.display()));
    let _ = fs::remove_file(format!("{}-0.log.mbtree", passlog.display()));

    if !status2.success() {
        return Err("FFmpeg pass 2 failed".into());
    }
    let size_mb = fs::metadata(output).map(|m| m.len() as f64 / 1_048_576.0).unwrap_or(0.0);
    Ok(format!("Saved {} ({:.2} MB @ {} kbps)", output.file_name().unwrap_or_default().to_string_lossy(), size_mb, video_kbps))
}

fn trim_clip(input: &Path, start: &str, duration: &str, output: &Path) -> Result<String, String> {
    let status = Command::new("ffmpeg")
        .args(["-y", "-ss", start, "-t", duration, "-i"])
        .arg(input)
        .args(["-c:v", "libx264", "-crf", "19", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart"])
        .arg(output)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("ffmpeg error: {e}"))?;
    if !status.success() {
        return Err("FFmpeg trim failed".into());
    }
    Ok(format!("Trimmed to {}", output.display()))
}

fn start_rolling_capture(buffer_dir: &Path, buffer_sec: u32, fps: u32) -> Option<Child> {
    let _ = fs::create_dir_all(buffer_dir);
    let seg_time = 5u32;
    let wrap = (buffer_sec / seg_time).max(2) + 1;
    let out_pattern = buffer_dir.join("seg_%02d.ts");

    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-y");
    #[cfg(target_os = "windows")]
    {
        cmd.args(["-f", "gdigrab", "-framerate", &fps.to_string(), "-i", "desktop"]);
    }
    #[cfg(target_os = "macos")]
    {
        cmd.args(["-f", "avfoundation", "-framerate", &fps.to_string(), "-i", "1:none"]);
    }
    #[cfg(target_os = "linux")]
    {
        cmd.args(["-f", "x11grab", "-framerate", &fps.to_string(), "-i", ":0.0"]);
    }

    cmd.args([
        "-c:v", "libx264",
        "-preset", "ultrafast",
        "-tune", "zerolatency",
        "-pix_fmt", "yuv420p",
        "-f", "segment",
        "-segment_time", &seg_time.to_string(),
        "-segment_wrap", &wrap.to_string(),
        "-reset_timestamps", "1",
    ])
    .arg(out_pattern)
    .stdout(Stdio::null())
    .stderr(Stdio::null());

    cmd.spawn().ok()
}

fn save_replay_buffer(state: &ClipState) -> Result<String, String> {
    let mut segs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&state.buffer_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("ts") {
                if let Ok(meta) = entry.metadata() {
                    if meta.len() > 4096 {
                        if let Ok(mt) = meta.modified() {
                            segs.push((mt, p));
                        }
                    }
                }
            }
        }
    }
    segs.sort_by_key(|(t, _)| *t);
    if segs.len() > 1 {
        // Drop the newest currently-being-written segment to avoid corrupt tail
        segs.pop();
    }
    if segs.is_empty() {
        return Err("Buffer warming up — wait 6 seconds and try again.".into());
    }

    let list_file = state.buffer_dir.join("concat.txt");
    let mut f = File::create(&list_file).map_err(|e| e.to_string())?;
    for (_, p) in &segs {
        let escaped = p.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
        writeln!(f, "file '{escaped}'").map_err(|e| e.to_string())?;
    }
    drop(f);

    let out_name = format!("replay_{}.mp4", timestamp_slug());
    let out_path = state.clips_dir.join(&out_name);
    let status = Command::new("ffmpeg")
        .args(["-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_file)
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(&out_path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;

    if !status.success() {
        return Err("Failed to stitch replay segments.".into());
    }
    Ok(format!("Saved {out_name} ({} segments)", segs.len()))
}

fn send_http(stream: &mut TcpStream, status: &str, ct: &str, body: &[u8]) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
}

fn handle_http(stream: TcpStream, state: Arc<ClipState>, save_lock: Arc<Mutex<()>>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let (method, path) = (parts[0], parts[1]);
    let mut s = reader.into_inner();

    match (method, path) {
        ("GET", "/") => send_http(&mut s, "200 OK", "text/html; charset=utf-8", UI_HTML.as_bytes()),
        ("GET", "/api/clips") => {
            let mut items = Vec::new();
            if let Ok(rd) = fs::read_dir(&state.clips_dir) {
                let mut rows: Vec<(String, u64)> = rd
                    .flatten()
                    .filter_map(|e| {
                        let m = e.metadata().ok()?;
                        if !m.is_file() { return None; }
                        Some((e.file_name().to_str()?.to_string(), m.len()))
                    })
                    .collect();
                rows.sort_by(|a, b| b.0.cmp(&a.0));
                for (n, sz) in rows {
                    items.push(format!("{{\"name\":\"{}\",\"size\":{}}}", n.replace('"', ""), sz));
                }
            }
            let json = format!(
                "{{\"buffer_sec\":{},\"fps\":{},\"clips\":[{}]}}",
                state.buffer_sec,
                state.fps,
                items.join(",")
            );
            send_http(&mut s, "200 OK", "application/json", json.as_bytes());
        }
        ("POST", "/api/save") => {
            let _g = save_lock.lock();
            match save_replay_buffer(&state) {
                Ok(msg) => send_http(&mut s, "200 OK", "text/plain", msg.as_bytes()),
                Err(err) => send_http(&mut s, "400 Bad Request", "text/plain", err.as_bytes()),
            }
        }
        ("POST", p) if p.starts_with("/api/discord/") => {
            let raw = &p["/api/discord/".len()..];
            let name = Path::new(raw).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let src = state.clips_dir.join(&name);
            let stem = Path::new(&name).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or(name);
            let dst = state.clips_dir.join(format!("{stem}_discord.mp4"));
            match compress_for_discord(&src, &dst, 9.5) {
                Ok(msg) => send_http(&mut s, "200 OK", "text/plain", msg.as_bytes()),
                Err(err) => send_http(&mut s, "500 Internal Server Error", "text/plain", err.as_bytes()),
            }
        }
        ("GET", p) if p.starts_with("/clip/") => {
            let raw = &p["/clip/".len()..];
            let name = Path::new(raw).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let file_path = state.clips_dir.join(&name);
            if let Ok(mut f) = File::open(&file_path) {
                let sz = f.metadata().map(|m| m.len()).unwrap_or(0);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nContent-Length: {sz}\r\nConnection: close\r\n\r\n"
                );
                if s.write_all(hdr.as_bytes()).is_ok() {
                    let _ = std::io::copy(&mut f, &mut s);
                }
            } else {
                send_http(&mut s, "404 Not Found", "text/plain", b"Not found");
            }
        }
        _ => send_http(&mut s, "404 Not Found", "text/plain", b"Not found"),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();

    // Direct CLI & drag-and-drop modes
    if args.len() >= 2 {
        match args[1].as_str() {
            "--help" | "-h" => {
                println!("AetherClip v0.1.0 — Sub-300KB Instant Replay & Discord (<10 MB) Compressor");
                println!("Usage:");
                println!("  AetherClip [--buffer 30] [--fps 30] [--port 7447]   Start rolling replay buffer + Web UI");
                println!("  AetherClip discord <in.mp4> [out.mp4]               2-pass compress under 9.5 MB for Discord");
                println!("  AetherClip trim <in.mp4> <start> <dur> [out.mp4]    Trim clip cleanly");
                println!("  AetherClip <any_video.mp4>                          Drag-and-drop: instant Discord <9.5 MB");
                return;
            }
            "discord" if args.len() >= 3 => {
                let inp = PathBuf::from(&args[2]);
                let out = args.get(3).map(PathBuf::from).unwrap_or_else(|| {
                    let stem = inp.file_stem().unwrap_or_default().to_string_lossy();
                    inp.with_file_name(format!("{stem}_discord.mp4"))
                });
                match compress_for_discord(&inp, &out, 9.5) {
                    Ok(m) => println!("[AetherClip] {m}"),
                    Err(e) => { eprintln!("[AetherClip] Error: {e}"); std::process::exit(1); }
                }
                return;
            }
            "trim" if args.len() >= 5 => {
                let inp = PathBuf::from(&args[2]);
                let out = args.get(5).map(PathBuf::from).unwrap_or_else(|| {
                    let stem = inp.file_stem().unwrap_or_default().to_string_lossy();
                    inp.with_file_name(format!("{stem}_trim.mp4"))
                });
                match trim_clip(&inp, &args[3], &args[4], &out) {
                    Ok(m) => println!("[AetherClip] {m}"),
                    Err(e) => { eprintln!("[AetherClip] Error: {e}"); std::process::exit(1); }
                }
                return;
            }
            maybe_file if !maybe_file.starts_with('-') && Path::new(maybe_file).is_file() => {
                let inp = PathBuf::from(maybe_file);
                let stem = inp.file_stem().unwrap_or_default().to_string_lossy();
                let out = inp.with_file_name(format!("{stem}_discord.mp4"));
                println!("[AetherClip] Drag-and-drop Discord compression: {}", inp.display());
                match compress_for_discord(&inp, &out, 9.5) {
                    Ok(m) => println!("[AetherClip] {m}"),
                    Err(e) => { eprintln!("[AetherClip] Error: {e}"); std::process::exit(1); }
                }
                return;
            }
            _ => {}
        }
    }

    let mut buffer_sec = 30u32;
    let mut fps = 30u32;
    let mut port = 7447u16;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--buffer" if i + 1 < args.len() => { buffer_sec = args[i + 1].parse().unwrap_or(30); i += 2; }
            "--fps" if i + 1 < args.len() => { fps = args[i + 1].parse().unwrap_or(30); i += 2; }
            "--port" if i + 1 < args.len() => { port = args[i + 1].parse().unwrap_or(7447); i += 2; }
            _ => i += 1,
        }
    }

    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let clips_dir = cwd.join("AetherClips");
    let buffer_dir = env::temp_dir().join("aetherclip_buffer");
    let _ = fs::create_dir_all(&clips_dir);
    let _ = fs::create_dir_all(&buffer_dir);

    let _capture = start_rolling_capture(&buffer_dir, buffer_sec, fps);
    let state = Arc::new(ClipState { buffer_dir, clips_dir: clips_dir.clone(), buffer_sec, fps });
    let save_lock = Arc::new(Mutex::new(()));

    let url = format!("http://127.0.0.1:{port}");
    println!("================================================");
    println!("  AetherClip v0.1.0 — Rolling Replay ({buffer_sec}s @ {fps}fps)");
    println!("  Dashboard : {url}");
    println!("  Clips Dir : {}", clips_dir.display());
    println!("  Press Ctrl+C to stop.");
    println!("================================================");

    #[cfg(target_os = "windows")]
    { let _ = Command::new("cmd").args(["/C", "start", "", &url]).spawn(); }

    let listener = TcpListener::bind(("127.0.0.1", port)).expect("Failed to bind local port");
    for stream in listener.incoming().flatten() {
        let st = Arc::clone(&state);
        let lk = Arc::clone(&save_lock);
        thread::spawn(move || handle_http(stream, st, lk));
    }
}
