use std::path::PathBuf;

#[test]
fn test_subtitle_srt_parser() {
    let srt_content = r#"1
00:00:01,500 --> 00:00:04,200
Hello, welcome to <b>AirMedia</b>!

2
00:00:05,000 --> 00:00:08,000
Ultra-lightweight GPU player.
Line 2 of subtitle.
"#;

    // Use our subtitle parser logic
    let cues = airmedia_test_parse_srt(srt_content);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].start_ms, 1500);
    assert_eq!(cues[0].end_ms, 4200);
    assert_eq!(cues[0].text, "Hello, welcome to AirMedia!");
    assert_eq!(cues[1].start_ms, 5000);
    assert_eq!(cues[1].end_ms, 8000);
    assert!(cues[1].text.contains("Line 2 of subtitle."));
}

#[test]
fn test_subtitle_vtt_parser() {
    let vtt_content = r#"WEBVTT

00:01.000 --> 00:03.500
WebVTT subtitle cue

00:04.000 --> 00:06.000
Second cue
"#;

    let cues = airmedia_test_parse_vtt(vtt_content);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].start_ms, 1000);
    assert_eq!(cues[0].end_ms, 3500);
    assert_eq!(cues[0].text, "WebVTT subtitle cue");
}

#[derive(Debug, PartialEq)]
struct Cue {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

fn airmedia_test_parse_srt(content: &str) -> Vec<Cue> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let blocks = normalized.split("\n\n");
    let mut cues = Vec::new();

    for block in blocks {
        let lines: Vec<&str> = block
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }

        let (time_line, text_start_idx) = if lines[0].contains("-->") {
            (lines[0], 1)
        } else if lines.len() > 1 && lines[1].contains("-->") {
            (lines[1], 2)
        } else {
            continue;
        };

        let parts: Vec<&str> = time_line.split("-->").collect();
        if parts.len() == 2 {
            let start = parse_ts(parts[0].trim());
            let end = parse_ts(parts[1].trim());
            if let (Some(s), Some(e)) = (start, end) {
                let text = lines[text_start_idx..].join("\n");
                let clean = strip_tags(&text);
                cues.push(Cue {
                    start_ms: s,
                    end_ms: e,
                    text: clean,
                });
            }
        }
    }
    cues
}

fn airmedia_test_parse_vtt(content: &str) -> Vec<Cue> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let blocks = normalized.split("\n\n");
    let mut cues = Vec::new();

    for block in blocks {
        let lines: Vec<&str> = block
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() || lines[0].starts_with("WEBVTT") {
            continue;
        }

        let (time_line, text_start_idx) = if lines[0].contains("-->") {
            (lines[0], 1)
        } else if lines.len() > 1 && lines[1].contains("-->") {
            (lines[1], 2)
        } else {
            continue;
        };

        let parts: Vec<&str> = time_line.split("-->").collect();
        if parts.len() == 2 {
            let start = parse_ts(parts[0].trim());
            let end = parse_ts(parts[1].trim());
            if let (Some(s), Some(e)) = (start, end) {
                let text = lines[text_start_idx..].join("\n");
                let clean = strip_tags(&text);
                cues.push(Cue {
                    start_ms: s,
                    end_ms: e,
                    text: clean,
                });
            }
        }
    }
    cues
}

fn parse_ts(s: &str) -> Option<u64> {
    let s = s.replace(',', ".");
    let colon_count = s.matches(':').count();
    if colon_count == 2 {
        let parts: Vec<&str> = s.split(':').collect();
        let h: u64 = parts[0].parse().ok()?;
        let m: u64 = parts[1].parse().ok()?;
        let sec_parts: Vec<&str> = parts[2].split('.').collect();
        let sec: u64 = sec_parts[0].parse().ok()?;
        let ms: u64 = if sec_parts.len() > 1 {
            let m_str = format!("{:0<3}", sec_parts[1]);
            m_str[..3.min(m_str.len())].parse().unwrap_or(0)
        } else {
            0
        };
        Some(h * 3600_000 + m * 60_000 + sec * 1000 + ms)
    } else if colon_count == 1 {
        let parts: Vec<&str> = s.split(':').collect();
        let m: u64 = parts[0].parse().ok()?;
        let sec_parts: Vec<&str> = parts[1].split('.').collect();
        let sec: u64 = sec_parts[0].parse().ok()?;
        let ms: u64 = if sec_parts.len() > 1 {
            let m_str = format!("{:0<3}", sec_parts[1]);
            m_str[..3.min(m_str.len())].parse().unwrap_or(0)
        } else {
            0
        };
        Some(m * 60_000 + sec * 1000 + ms)
    } else {
        None
    }
}

fn strip_tags(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        if c == '<' {
            inside = true;
        } else if c == '>' {
            inside = false;
        } else if !inside {
            result.push(c);
        }
    }
    result
}

#[test]
fn test_media_file_probe() {
    use airmedia::media::check_dependencies;
    use airmedia::media::probe::MediaInfo;

    let test_file = PathBuf::from("test_media.mp4");
    if !test_file.exists() {
        return;
    }

    let status = check_dependencies();
    if status.ffprobe.is_found() {
        let info = MediaInfo::probe(&test_file)
            .expect("MediaInfo probe should succeed when ffprobe is found");
        let dims = info.video_dimensions();
        assert_eq!(dims, Some((1280, 720)));
        assert!(info.duration_seconds() > 0.0);
        let has_h264 = info
            .primary_video_stream()
            .map_or(false, |s| s.codec_name.as_deref() == Some("h264"));
        assert!(has_h264, "Video codec should be h264");
    } else {
        // When ffprobe is missing, MediaInfo::probe should gracefully return an informative error
        let res = MediaInfo::probe(&test_file);
        assert!(res.is_err(), "Should return error when ffprobe is missing");
        let err_msg = res.unwrap_err();
        assert!(
            err_msg.contains("ffprobe") || err_msg.contains("installed"),
            "Error message should mention ffprobe or installation: {err_msg}"
        );
    }
}

#[test]
fn test_dependency_detection() {
    use airmedia::media::dependency::{check_dependencies, locate_binary, CodecLocation};

    let (path, loc) = locate_binary("ffmpeg");
    println!("FFmpeg binary located at: {} ({:?})", path.display(), loc);
    let status = check_dependencies();
    println!(
        "Dependency status: ready={}, is_preinstalled={}, ffmpeg={:?}, ffprobe={:?}",
        status.is_ready(),
        status.is_preinstalled(),
        status.ffmpeg,
        status.ffprobe
    );

    // Consistency checks on DependencyStatus
    assert_eq!(
        status.is_ready(),
        status.ffmpeg.is_found() && status.ffprobe.is_found(),
        "is_ready must match whether both ffmpeg and ffprobe are found"
    );

    let is_preinstalled = matches!(status.ffmpeg, CodecLocation::Preinstalled(_))
        || matches!(status.ffprobe, CodecLocation::Preinstalled(_));
    assert_eq!(
        status.is_preinstalled(),
        is_preinstalled,
        "is_preinstalled must match whether ffmpeg or ffprobe is preinstalled"
    );

    // Verify CodecLocation helper methods across all variants
    let missing = CodecLocation::Missing;
    assert!(!missing.is_found());
    assert!(missing.path().is_none());
    assert_eq!(missing.display_label(), "Not Found");

    let dummy_path = std::path::PathBuf::from("dummy_bin_path");
    assert!(CodecLocation::Portable(dummy_path.clone()).is_found());
    assert!(CodecLocation::LocalApp(dummy_path.clone()).is_found());
    assert!(CodecLocation::Preinstalled(dummy_path).is_found());

    // Non-existent binary should be reported as Missing
    let (_, non_existent_loc) = locate_binary("airmedia_nonexistent_binary_xyz_123");
    assert_eq!(non_existent_loc, CodecLocation::Missing);

    if status.is_ready() {
        assert!(status.ffmpeg.is_found());
        assert!(status.ffprobe.is_found());
        assert!(status.ffmpeg.path().is_some());
        assert!(status.ffprobe.path().is_some());
    }
}

#[test]
fn test_image_formats_save() {
    let width = 2;
    let height = 2;
    let rgba = vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
    ];
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|c| [c[0], c[1], c[2]])
        .collect();
    let temp_dir = std::env::temp_dir();
    let jpg_path = temp_dir.join("test_airmedia_shot.jpg");
    let png_path = temp_dir.join("test_airmedia_shot.png");
    let bmp_path = temp_dir.join("test_airmedia_shot.bmp");

    image::save_buffer_with_format(
        &jpg_path,
        &rgb,
        width,
        height,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    image::save_buffer_with_format(
        &png_path,
        &rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    image::save_buffer_with_format(
        &bmp_path,
        &rgb,
        width,
        height,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Bmp,
    )
    .unwrap();

    assert!(jpg_path.exists());
    assert!(png_path.exists());
    assert!(bmp_path.exists());

    let _ = std::fs::remove_file(jpg_path);
    let _ = std::fs::remove_file(png_path);
    let _ = std::fs::remove_file(bmp_path);
}

#[test]
fn test_preferences_defaults_and_serialization() {
    use airmedia::media::{default_pictures_dir, ScreenshotFormat};
    use airmedia::ui::preferences_dialog::PreferencesState;

    let default_prefs = PreferencesState::default();
    assert_eq!(default_prefs.screenshot_format, ScreenshotFormat::Jpg);
    assert_eq!(default_prefs.screenshot_dir, default_pictures_dir());

    let json = serde_json::to_string_pretty(&default_prefs).expect("Serialize preferences");
    let deserialized: PreferencesState =
        serde_json::from_str(&json).expect("Deserialize preferences");
    assert_eq!(deserialized.screenshot_format, ScreenshotFormat::Jpg);
    assert_eq!(deserialized.screenshot_dir, default_pictures_dir());
}

#[test]
fn test_media_player_step_frame_and_screenshot() {
    use airmedia::media::{check_dependencies, MediaPlayer, ScreenshotFormat};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    let test_file = PathBuf::from("test_media.mp4");
    if !test_file.exists() {
        return;
    }
    if !check_dependencies().is_ready() {
        // ffprobe (probing) is still required to load a file.
        return;
    }

    // Headless (vo=null, ao=null): no window or audio device needed.
    let mut player = MediaPlayer::new();
    player.set_init_option("ao", "null");
    if let Err(e) = player.engine_available() {
        eprintln!("skipping: libmpv not found ({e})");
        return;
    }

    player.load_file(&test_file).expect("Should load test_media.mp4");
    let start = Instant::now();
    while player.current_time_secs() <= 0.0 && start.elapsed() < Duration::from_secs(10) {
        player.poll_background();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(player.current_time_secs() > 0.0, "playback should start within 10s");

    player.pause();
    assert!(!player.is_playing);

    let temp_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("airmedia_test_shots");
    let path1 = match player.take_screenshot(&temp_dir, ScreenshotFormat::Jpg) {
        Ok(p) => p,
        Err(e) => panic!("Screenshot 1 should succeed with vo=null: {e}"),
    };
    assert!(path1.exists(), "Screenshot file should exist: {}", path1.display());
    assert_eq!(path1.extension().and_then(|e| e.to_str()), Some("jpg"));

    let time_before = player.current_time_secs();
    player.step_frame(true);
    std::thread::sleep(Duration::from_millis(300));
    let time_after = player.current_time_secs();
    assert!(time_after > time_before, "Stepping a frame forward should advance time ({time_before} -> {time_after})");

    let path2 = player
        .take_screenshot(&temp_dir, ScreenshotFormat::Png)
        .expect("PNG screenshot should succeed");
    assert!(path2.exists(), "PNG screenshot should exist: {}", path2.display());
    assert_eq!(path2.extension().and_then(|e| e.to_str()), Some("png"));

    player.seek(0.0);
    std::thread::sleep(Duration::from_millis(300));
    assert!(player.current_time_secs() < time_after, "exact seek back to the start");

    player.stop();
    assert!(!player.is_playing);

    let _ = std::fs::remove_file(path1);
    let _ = std::fs::remove_file(path2);
    let _ = std::fs::remove_dir(temp_dir);
}

#[test]
fn test_clip_export_job_fast_and_precise_and_cancel() {
    use airmedia::clip::{ClipExportMode, ClipRange};
    use airmedia::media::check_dependencies;
    use airmedia::media::clip_export::{ClipExportJob, ClipExportPoll};
    use airmedia::media::probe::MediaInfo;
    use std::path::PathBuf;

    let test_file = PathBuf::from("test_media.mp4");
    if !test_file.exists() {
        return;
    }

    let status = check_dependencies();
    if !status.is_ready() {
        return;
    }

    let temp_dir = std::env::temp_dir().join("airmedia_clip_test");
    let _ = std::fs::create_dir_all(&temp_dir);

    // 1. Fast mode export
    let fast_out = temp_dir.join("test_clip_fast.mp4");
    let _ = std::fs::remove_file(&fast_out);
    let range_fast = ClipRange {
        start: 1.0,
        end: 4.0,
    };
    let mut job_fast = ClipExportJob::start(
        &test_file,
        &fast_out,
        range_fast,
        ClipExportMode::Fast,
        true,
    )
    .expect("Fast clip export should start");

    let start = std::time::Instant::now();
    let mut completed_fast = false;
    while start.elapsed() < std::time::Duration::from_secs(15) {
        match job_fast.poll() {
            ClipExportPoll::Running { .. } => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            ClipExportPoll::Success(p) => {
                assert_eq!(p, fast_out);
                completed_fast = true;
                break;
            }
            ClipExportPoll::Failed(err) => panic!("Fast clip export failed: {err}"),
            ClipExportPoll::Cancelled => panic!("Fast clip export unexpectedly cancelled"),
        }
    }
    assert!(
        completed_fast,
        "Fast clip export should complete within 15s"
    );
    assert!(fast_out.exists(), "Fast clip file should exist");
    let info_fast = MediaInfo::probe(&fast_out).expect("Fast clip should probe successfully");
    assert!(
        (info_fast.duration_seconds() - 3.0).abs() < 2.5,
        "Fast clip duration ({}) should be within nearest keyframe bounds (~3.0s)",
        info_fast.duration_seconds()
    );

    // 2. Precise mode export (re-encoded, accurate within 1 frame)
    let precise_out = temp_dir.join("test_clip_precise.mp4");
    let _ = std::fs::remove_file(&precise_out);
    let range_precise = ClipRange {
        start: 2.0,
        end: 5.0,
    };
    let mut job_precise = ClipExportJob::start(
        &test_file,
        &precise_out,
        range_precise,
        ClipExportMode::Precise,
        true,
    )
    .expect("Precise clip export should start");

    let start = std::time::Instant::now();
    let mut completed_precise = false;
    while start.elapsed() < std::time::Duration::from_secs(20) {
        match job_precise.poll() {
            ClipExportPoll::Running { .. } => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            ClipExportPoll::Success(p) => {
                assert_eq!(p, precise_out);
                completed_precise = true;
                break;
            }
            ClipExportPoll::Failed(err) => panic!("Precise clip export failed: {err}"),
            ClipExportPoll::Cancelled => panic!("Precise clip export unexpectedly cancelled"),
        }
    }
    assert!(
        completed_precise,
        "Precise clip export should complete within 20s"
    );
    assert!(precise_out.exists(), "Precise clip file should exist");
    let info_precise =
        MediaInfo::probe(&precise_out).expect("Precise clip should probe successfully");
    assert!(
        (info_precise.duration_seconds() - 3.0).abs() < 0.1,
        "Precise clip duration ({}) should be within 1 frame (0.1s) of 3.0s",
        info_precise.duration_seconds()
    );

    // 3. Cancel export
    let cancel_out = temp_dir.join("test_clip_cancel.mp4");
    let _ = std::fs::remove_file(&cancel_out);
    let range_cancel = ClipRange {
        start: 0.0,
        end: 8.0,
    };
    let mut job_cancel = ClipExportJob::start(
        &test_file,
        &cancel_out,
        range_cancel,
        ClipExportMode::Precise,
        true,
    )
    .expect("Cancel test job should start");

    // Immediately cancel
    job_cancel.cancel();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let poll_res = job_cancel.poll();
    assert!(
        matches!(poll_res, ClipExportPoll::Cancelled),
        "Poll after cancel should return Cancelled: {:?}",
        poll_res
    );
    assert!(
        !cancel_out.exists(),
        "Partial file should be cleaned up on cancel: {}",
        cancel_out.display()
    );

    // Cleanup
    let _ = std::fs::remove_file(fast_out);
    let _ = std::fs::remove_file(precise_out);
    let _ = std::fs::remove_file(cancel_out);
    let _ = std::fs::remove_dir(temp_dir);
}

#[test]
fn test_audio_language_selection_in_multi_audio_files() {
    use airmedia::media::{check_dependencies, create_hidden_command, MediaPlayer};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    if !check_dependencies().is_ready() {
        return;
    }
    let mut player = MediaPlayer::new();
    player.set_init_option("ao", "null");
    if let Err(e) = player.engine_available() {
        eprintln!("skipping: libmpv not found ({e})");
        return;
    }

    // English is the file's default; Hindi and Tamil follow.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("airmedia_multi_audio_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("multi.mkv");
    let mut cmd = create_hidden_command("ffmpeg");
    cmd.args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=64x36:r=5:d=20"]);
    for freq in [440, 660, 880] {
        cmd.args(["-f", "lavfi", "-i", &format!("sine={freq}:r=8000:d=20")]);
    }
    cmd.args(["-map", "0", "-map", "1", "-map", "2", "-map", "3", "-c:v", "mpeg4", "-c:a", "pcm_s16le"]);
    cmd.args(["-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=hin", "-metadata:s:a:2", "language=tam"]);
    cmd.args(["-disposition:a:0", "default"]).arg(&file);
    assert!(cmd.status().unwrap().success());

    // What the engine itself reports as selected, once playback runs.
    let settled = |player: &mut MediaPlayer| {
        let start = Instant::now();
        while player.current_time_secs() <= 0.0 && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(30));
        }
        std::thread::sleep(Duration::from_millis(200));
        player.poll_background();
        player.active_audio_track
    };

    player.load_file(&file).unwrap();
    assert_eq!(settled(&mut player), 0, "without a preference the file decides");
    assert_eq!(player.audio_track_labels().len(), 3);
    assert!(player.audio_track_labels()[1].starts_with("Hindi"));

    player.set_preferred_audio(Some("hi".into()));
    player.load_file(&file).unwrap();
    assert_eq!(settled(&mut player), 1, "the preferred language wins over the default track");

    assert!(player.cycle_audio_track().unwrap().starts_with("Tamil"));
    assert_eq!(settled(&mut player), 2);
    player.load_file(&file).unwrap();
    assert_eq!(settled(&mut player), 2, "the next file keeps the language picked by hand");
    assert!(player.cycle_audio_track().unwrap().starts_with("English"), "wraps around");

    player.stop();
    drop(player);
    let _ = std::fs::remove_dir_all(dir);
}
