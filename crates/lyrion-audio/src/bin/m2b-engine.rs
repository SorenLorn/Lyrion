//! `m2b-engine` — manual real-device validation CLI for the M2-B AudioEngine.
//!
//! Not part of the product API. Generates WAV fixtures, lists devices and
//! drives a real engine session with scripted pause/resume/seek/device-switch
//! actions, printing snapshots, events and diagnostics for the report.

use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use lyrion_audio::{AudioEngine, AudioEvent, AudioEventKind, AudioSource, EngineOptions};
use lyrion_core::PlaybackStatus;

#[derive(Default)]
struct CliOptions {
    device: Option<String>,
    start_ms: u64,
    no_autoplay: bool,
    play_delay_ms: Option<u64>,
    duration_ms: Option<u64>,
    pause_at_ms: Option<u64>,
    resume_after_ms: Option<u64>,
    seek_ms: Option<u64>,
    seek_at_ms: u64,
    rapid_seeks: Option<u32>,
    action_delay_ms: u64,
    switch_device: Option<String>,
    switch_at_ms: Option<u64>,
    stop_at_ms: Option<u64>,
    poll_ms: u64,
    volume: f32,
    idle_ms: u64,
}

fn usage() {
    println!(
        "m2b-engine — M2-B audio engine validation CLI\n\
         \n\
         Usage:\n\
           m2b-engine --list\n\
           m2b-engine --gen-wav <path> [--rate <hz>] [--channels <n>] [--seconds <s>]\n\
                                   [--freq <hz>] [--amplitude <0..1>]\n\
           m2b-engine --play <file> [options]\n\
         Options:\n\
           --device <id-or-name>       output device selector (default: system default)\n\
           --start-ms <ms>             start position\n\
           --no-autoplay               load without auto-play (Ready)\n\
           --play-delay-ms <ms>        with --no-autoplay: call Play after this delay\n\
           --duration-ms <ms>          stop the CLI loop after wall time (natural end exits earlier)\n\
           --pause-at-ms <ms>          pause once at this wall offset after playback starts\n\
           --resume-after-ms <ms>      resume after pausing for this long\n\
           --seek-ms <ms>              seek once (default at +300 ms)\n\
           --seek-at-ms <ms>           delay before --seek-ms\n\
           --rapid-seeks <n>           issue n consecutive seeks quickly\n\
           --action-delay-ms <ms>      delay before rapid seeks (default 300)\n\
           --switch-device <selector>  switch output device once\n\
           --switch-at-ms <ms>         delay before switching device (default 500)\n\
           --stop-at-ms <ms>           call Stop at this offset\n\
           --volume <0..1>             initial volume\n\
           --idle-ms <ms>              stay idle (no stream) before Load for resource sampling\n\
           --poll-ms <ms>              snapshot print interval (default 250)"
    );
}

fn parse_u64(value: &str, name: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("invalid integer for {name}: {value}"))
}

fn parse_f32(value: &str, name: &str) -> Result<f32, String> {
    value
        .parse::<f32>()
        .map_err(|_| format!("invalid number for {name}: {value}"))
}

fn parse_args(args: &[String]) -> Result<CliOptions, String> {
    let mut opts = CliOptions {
        seek_at_ms: 300,
        action_delay_ms: 300,
        pause_at_ms: None,
        poll_ms: 250,
        volume: 1.0,
        switch_at_ms: Some(500),
        ..Default::default()
    };
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let take = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        match arg {
            "--device" => opts.device = Some(take(&mut i)?),
            "--start-ms" => opts.start_ms = parse_u64(&take(&mut i)?, arg)?,
            "--no-autoplay" => opts.no_autoplay = true,
            "--play-delay-ms" => opts.play_delay_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--duration-ms" => opts.duration_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--pause-at-ms" => opts.pause_at_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--resume-after-ms" => opts.resume_after_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--seek-ms" => opts.seek_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--seek-at-ms" => opts.seek_at_ms = parse_u64(&take(&mut i)?, arg)?,
            "--rapid-seeks" => opts.rapid_seeks = Some(parse_u64(&take(&mut i)?, arg)? as u32),
            "--action-delay-ms" => opts.action_delay_ms = parse_u64(&take(&mut i)?, arg)?,
            "--switch-device" => opts.switch_device = Some(take(&mut i)?),
            "--switch-at-ms" => opts.switch_at_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--stop-at-ms" => opts.stop_at_ms = Some(parse_u64(&take(&mut i)?, arg)?),
            "--poll-ms" => opts.poll_ms = parse_u64(&take(&mut i)?, arg)?.max(1),
            "--volume" => opts.volume = parse_f32(&take(&mut i)?, arg)?,
            "--idle-ms" => opts.idle_ms = parse_u64(&take(&mut i)?, arg)?,
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }
    Ok(opts)
}

fn write_wav(
    path: &PathBuf,
    rate: u32,
    channels: u16,
    seconds: f64,
    freq: f64,
    amplitude: f32,
) -> Result<(), String> {
    let frames = (f64::from(rate) * seconds).round() as usize;
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for n in 0..frames {
        let phase = std::f64::consts::TAU * freq * (n as f64) / f64::from(rate);
        let s = ((phase.sin() as f32) * amplitude * 32767.0)
            .round()
            .clamp(-32768.0, 32767.0) as i16;
        for ch in 0..channels {
            // For multichannel fixtures give each channel a distinct amplitude
            // so downmix audibly includes center/surround content.
            let gain = match channels {
                1 | 2 => 1.1f32,
                6 => match ch {
                    0 | 1 => 1.0,
                    2 => 0.8,
                    3 => 0.5,
                    4 | 5 => 0.6,
                    _ => 0.2,
                },
                _ => 1.0 - 0.1 * f32::from(ch.min(7)),
            };
            samples.push(((f32::from(s) * gain).round()) as i16);
        }
    }
    let data_len = samples.len() * 2;
    let bits = 16u16;
    let block_align = channels * (bits / 8);
    let byte_rate = rate * u32::from(block_align);
    let extensible = channels > 2;
    let fmt_len: u32 = if extensible { 40 } else { 16 };
    let riff_len = 4 + (8 + fmt_len) + (8 + data_len as u32);
    let mut bytes = Vec::with_capacity(8 + riff_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_len.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&fmt_len.to_le_bytes());
    if extensible {
        bytes.extend_from_slice(&0xFFFEu16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(&22u16.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        let mask: u32 = match channels {
            6 => 0x3F,
            8 => 0x63F,
            _ => (1u32 << channels.min(18)) - 1,
        };
        bytes.extend_from_slice(&mask.to_le_bytes());
        // KSDATAFORMAT_SUBTYPE_PCM
        bytes.extend_from_slice(&[
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38,
            0x9B, 0x71,
        ]);
    } else {
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in &samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
    }
    let mut file = BufWriter::new(File::create(path).map_err(|e| format!("create failed: {e}"))?);
    file.write_all(&bytes)
        .map_err(|e| format!("write failed: {e}"))?;
    file.flush().map_err(|e| format!("flush failed: {e}"))?;
    println!(
        "WAV_WRITTEN path={} rate={} channels={} seconds={} bytes={}",
        path.display(),
        rate,
        channels,
        seconds,
        bytes.len()
    );
    Ok(())
}

fn cmd_list() -> ExitCode {
    match lyrion_audio::list_output_devices() {
        Ok(devices) => {
            for d in devices {
                let default = d.default_config.as_ref().map(|c| {
                    format!(
                        "{} Hz, {} ch, {}",
                        c.sample_rate, c.channels, c.sample_format
                    )
                });
                println!(
                    "DEVICE index={} default={} name=\"{}\" id={} default_config={}",
                    d.index,
                    d.is_default,
                    d.name,
                    d.id,
                    default.unwrap_or_else(|| "none".to_string())
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ERROR list_output_devices failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn describe_event(event: &AudioEvent) -> String {
    let meta = &event.meta;
    match &event.kind {
        AudioEventKind::StateChanged(s) => format!(
            "EVENT state status={:?} pos_ms={} dur_ms={:?} epoch={} revision={} request_id={:?} buffering={} err={:?}",
            s.status,
            s.position_ms,
            s.duration_ms,
            s.epoch,
            meta.revision,
            meta.request_id,
            s.buffering,
            s.error.as_ref().map(|e| e.code)
        ),
        AudioEventKind::PositionTick {
            position_ms,
            at_unix_ms,
            track_id,
            duration_ms,
        } => format!(
            "EVENT tick pos_ms={position_ms} at_unix_ms={at_unix_ms} track_id={track_id:?} dur_ms={duration_ms:?} epoch={} revision={} request_id={:?}",
            meta.epoch, meta.revision, meta.request_id
        ),
        AudioEventKind::TrackEnded { track_id } => {
            format!(
                "EVENT track_ended track_id={track_id:?} epoch={} revision={} request_id={:?}",
                meta.epoch, meta.revision, meta.request_id
            )
        }
        AudioEventKind::Error { error, track_id } => {
            format!(
                "EVENT error code={:?} retryable={} msg=\"{}\" track_id={track_id:?} epoch={} revision={} request_id={:?}",
                error.code, error.retryable, error.message, meta.epoch, meta.revision, meta.request_id
            )
        }
        AudioEventKind::DeviceChanged { device_id, name } => {
            format!(
                "EVENT device_changed id={device_id:?} name=\"{name}\" epoch={} revision={} request_id={:?}",
                meta.epoch, meta.revision, meta.request_id
            )
        }
        AudioEventKind::Underrun { count_delta } => {
            format!(
                "EVENT underrun count_delta={count_delta} epoch={} revision={} request_id={:?}",
                meta.epoch, meta.revision, meta.request_id
            )
        }
    }
}

fn cmd_play(args: &[String], file: PathBuf) -> ExitCode {
    let opts = match parse_args(args) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("ERROR {e}");
            return ExitCode::from(2);
        }
    };
    if !file.is_file() {
        eprintln!("ERROR file not found: {}", file.display());
        return ExitCode::from(2);
    }
    let engine_options = EngineOptions {
        output_device_id: opts.device.clone(),
        volume: opts.volume,
        muted: false,
        event_capacity: 4096,
        recovery_backoff_ms: 400,
    };
    let engine = match AudioEngine::start(engine_options) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("ERROR engine start failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    let handle = engine.handle();
    let events = engine.events();
    if opts.idle_ms > 0 {
        println!("IDLE_START idle_ms={}", opts.idle_ms);
        thread::sleep(Duration::from_millis(opts.idle_ms));
        println!("IDLE_END wall_ms={}", opts.idle_ms);
    }
    let t0 = Instant::now();
    if let Err(e) = handle.load(
        AudioSource::LocalFile { path: file.clone() },
        opts.start_ms,
        !opts.no_autoplay,
        Some("cli-track".to_string()),
    ) {
        eprintln!("ERROR load failed: {e}");
        engine.shutdown();
        return ExitCode::FAILURE;
    }
    println!(
        "LOADED file=\"{}\" start_ms={} autoplay={} device_selector={:?}",
        file.display(),
        opts.start_ms,
        !opts.no_autoplay,
        opts.device
    );

    let mut t_playing: Option<Instant> = None;
    let mut last_status: Option<PlaybackStatus> = None;
    let mut next_poll = Instant::now();
    let mut paused_once = false;
    let mut paused_at: Option<Instant> = None;
    let mut did_seek = false;
    let mut did_rapid = false;
    let mut did_switch = false;
    let mut did_stop = false;
    let mut did_delayed_play = false;
    let mut exit_code = ExitCode::SUCCESS;
    let guard_ms = opts
        .duration_ms
        .unwrap_or(300_000)
        .saturating_add(30_000)
        .max(15_000);
    let mut reported_device = false;

    loop {
        while let Ok(event) = events.try_recv() {
            println!("{}", describe_event(&event));
        }
        let snap = handle.snapshot();
        let diag = handle.diagnostics();
        if !reported_device {
            if let Some(name) = diag.output_device_name.as_ref() {
                reported_device = true;
                println!(
                    "OUTPUT device_name=\"{}\" id={:?} rate={:?} channels={:?} format={:?}",
                    name,
                    diag.output_device_id,
                    diag.output_sample_rate,
                    diag.output_channels,
                    diag.output_sample_format
                );
            }
        }
        if last_status != Some(snap.status) {
            last_status = Some(snap.status);
            println!(
                "STATUS_CHANGED wall_ms={} status={:?} pos_ms={} dur_ms={:?} epoch={} buffering={} err={:?}",
                t0.elapsed().as_millis(),
                snap.status,
                snap.position_ms,
                snap.duration_ms,
                snap.epoch,
                snap.buffering,
                snap.error.as_ref().map(|e| e.code)
            );
        }
        if snap.status == PlaybackStatus::Playing && t_playing.is_none() {
            t_playing = Some(Instant::now());
            println!(
                "PLAYING_STARTED wall_ms={} pos_ms={} latency_ms={:.2}",
                t0.elapsed().as_millis(),
                snap.position_ms,
                f64::from(diag.latency_us) / 1000.0
            );
        }

        if opts.no_autoplay && !did_delayed_play {
            if let Some(delay) = opts.play_delay_ms {
                if t0.elapsed() >= Duration::from_millis(delay) {
                    did_delayed_play = true;
                    println!("ACTION play wall_ms={}", t0.elapsed().as_millis());
                    if let Err(e) = handle.play() {
                        println!("ACTION_ERROR play error={e}");
                    }
                }
            }
        }

        if let Some(play_started) = t_playing {
            let elapsed = play_started.elapsed().as_millis() as u64;
            if let (Some(pause_ms), Some(resume_ms)) = (opts.pause_at_ms, opts.resume_after_ms) {
                if !paused_once && elapsed >= pause_ms {
                    paused_once = true;
                    println!("ACTION pause wall_ms={}", t0.elapsed().as_millis());
                    if let Err(e) = handle.pause() {
                        println!("ACTION_ERROR pause error={e}");
                    }
                    paused_at = Some(Instant::now());
                }
                if let Some(paused) = paused_at {
                    if paused.elapsed() >= Duration::from_millis(resume_ms) {
                        paused_at = None;
                        println!(
                            "ACTION resume wall_ms={} paused_for_ms={}",
                            t0.elapsed().as_millis(),
                            paused.elapsed().as_millis()
                        );
                        if let Err(e) = handle.play() {
                            println!("ACTION_ERROR resume error={e}");
                        }
                    }
                }
            }
            if let Some(count) = opts.rapid_seeks {
                if !did_rapid && elapsed >= opts.action_delay_ms {
                    did_rapid = true;
                    let duration = snap.duration_ms.unwrap_or(60_000).max(1);
                    for index in 0..count {
                        let pos = ((u64::from(index) + 1) * 137) % duration;
                        let result = handle.seek(pos);
                        println!(
                            "ACTION rapid_seek index={index} pos_ms={pos} result={:?}",
                            result.map_err(|e| e.to_string())
                        );
                    }
                }
            }
            if let Some(seek_ms) = opts.seek_ms {
                if !did_seek && elapsed >= opts.seek_at_ms {
                    did_seek = true;
                    let result = handle.seek(seek_ms);
                    println!(
                        "ACTION seek target_ms={seek_ms} result={:?}",
                        result.map_err(|e| e.to_string())
                    );
                }
            }
            if let (Some(target), Some(at_ms)) = (opts.switch_device.as_ref(), opts.switch_at_ms) {
                if !did_switch && elapsed >= at_ms {
                    did_switch = true;
                    let selector = if target.eq_ignore_ascii_case("default") {
                        None
                    } else {
                        Some(target.clone())
                    };
                    let result = handle.set_output_device(selector);
                    println!(
                        "ACTION switch_device target=\"{target}\" result={:?}",
                        result.map_err(|e| e.to_string())
                    );
                }
            }
            if let Some(stop_at) = opts.stop_at_ms {
                if !did_stop && elapsed >= stop_at {
                    did_stop = true;
                    let result = handle.stop();
                    println!("ACTION stop result={:?}", result.map_err(|e| e.to_string()));
                }
            }
        }

        if next_poll <= Instant::now() {
            next_poll = Instant::now() + Duration::from_millis(opts.poll_ms);
            println!(
                "SNAP wall_ms={} status={:?} pos_ms={} dur_ms={:?} epoch={} buffering={} rendered_frames={} underrun_frames={} callbacks={} max_cb_frames={} stream_errors={}",
                t0.elapsed().as_millis(),
                snap.status,
                snap.position_ms,
                snap.duration_ms,
                snap.epoch,
                snap.buffering,
                diag.frames_rendered,
                diag.underrun_frames,
                diag.callback_count,
                diag.max_callback_frames,
                diag.stream_error_count,
            );
        }

        if did_stop && snap.status == PlaybackStatus::Stopped {
            println!("STOPPED_OK wall_ms={}", t0.elapsed().as_millis());
            break;
        }
        if opts.stop_at_ms.is_none()
            && opts.duration_ms.is_none()
            && t_playing.is_some()
            && matches!(snap.status, PlaybackStatus::Ended)
        {
            println!("TRACK_ENDED_NATURAL wall_ms={}", t0.elapsed().as_millis());
            break;
        }
        if snap.status == PlaybackStatus::Ended {
            println!("TRACK_ENDED wall_ms={}", t0.elapsed().as_millis());
            break;
        }
        if let Some(limit) = opts.duration_ms {
            if t0.elapsed() >= Duration::from_millis(limit) {
                println!("DURATION_REACHED wall_ms={}", t0.elapsed().as_millis());
                break;
            }
        }
        if snap.status == PlaybackStatus::Error {
            println!(
                "ERROR_STATE wall_ms={} error={:?}",
                t0.elapsed().as_millis(),
                snap.error
            );
            exit_code = ExitCode::FAILURE;
            break;
        }
        if t0.elapsed() >= Duration::from_millis(guard_ms) {
            println!("GUARD_TIMEOUT wall_ms={}", t0.elapsed().as_millis());
            exit_code = ExitCode::FAILURE;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    let final_snap = handle.snapshot();
    let final_diag = handle.diagnostics();
    let wall_ms = t0.elapsed().as_millis() as u64;
    let rendered_ms = if let Some(rate) = final_diag.output_sample_rate {
        if rate > 0 {
            final_diag.frames_rendered as f64 * 1000.0 / f64::from(rate)
        } else {
            0.0
        }
    } else {
        0.0
    };
    println!(
        "FINAL wall_ms={wall_ms} status={:?} pos_ms={} dur_ms={:?} epoch={} rendered_frames={} rendered_ms={rendered_ms:.3} latency_ms={:.2} underrun_frames={} submitted_frames={} callbacks={} max_cb_frames={} stream_errors={} internal_warnings={} detached_decoders={} output_device={:?} output_rate={:?} output_channels={:?}",
        final_snap.status,
        final_snap.position_ms,
        final_snap.duration_ms,
        final_snap.epoch,
        final_diag.frames_rendered,
        f64::from(final_diag.latency_us) / 1000.0,
        final_diag.underrun_frames,
        final_diag.submitted_frames,
        final_diag.callback_count,
        final_diag.max_callback_frames,
        final_diag.stream_error_count,
        final_diag.internal_warning_count,
        final_diag.detached_decoders,
        final_diag.output_device_name,
        final_diag.output_sample_rate,
        final_diag.output_channels,
    );
    engine.shutdown();
    println!("SHUTDOWN_OK wall_total_ms={}", t0.elapsed().as_millis());
    exit_code
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        return ExitCode::from(2);
    }
    match args[0].as_str() {
        "--list" => cmd_list(),
        "--gen-wav" => {
            let mut path: Option<PathBuf> = None;
            let mut rate = 48_000u32;
            let mut channels = 2u16;
            let mut seconds = 1.0f64;
            let mut freq = 440.0f64;
            let mut amplitude = 0.5f32;
            let mut i = 1usize;
            while i < args.len() {
                let arg = args[i].as_str();
                let value = || {
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| format!("missing value for {arg}"))
                };
                let parsed = match arg {
                    "--rate" => value().and_then(|v| parse_u64(&v, arg)).map(|v| {
                        rate = v as u32;
                    }),
                    "--channels" => value().and_then(|v| parse_u64(&v, arg)).map(|v| {
                        channels = v as u16;
                    }),
                    "--seconds" => value().and_then(|v| parse_f32(&v, arg)).map(|v| {
                        seconds = f64::from(v);
                    }),
                    "--freq" => value().and_then(|v| parse_f32(&v, arg)).map(|v| {
                        freq = f64::from(v);
                    }),
                    "--amplitude" => value().and_then(|v| parse_f32(&v, arg)).map(|v| {
                        amplitude = v;
                    }),
                    other if other.starts_with("--") => Err(format!("unknown option: {other}")),
                    other => {
                        path = Some(PathBuf::from(other));
                        Ok(())
                    }
                };
                if let Err(e) = parsed {
                    eprintln!("ERROR {e}");
                    return ExitCode::from(2);
                }
                if arg.starts_with("--") {
                    i += 1;
                }
                i += 1;
            }
            let Some(path) = path else {
                eprintln!("ERROR --gen-wav requires a path");
                return ExitCode::from(2);
            };
            match write_wav(&path, rate, channels, seconds, freq, amplitude) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("ERROR {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "--play" => {
            let rest = &args[1..];
            let mut file: Option<PathBuf> = None;
            let mut option_args: Vec<String> = Vec::new();
            let mut i = 0usize;
            while i < rest.len() {
                let arg = rest[i].as_str();
                if arg.starts_with("--") {
                    option_args.push(arg.to_string());
                    let takes_value = matches!(
                        arg,
                        "--device"
                            | "--start-ms"
                            | "--play-delay-ms"
                            | "--duration-ms"
                            | "--pause-at-ms"
                            | "--resume-after-ms"
                            | "--seek-ms"
                            | "--seek-at-ms"
                            | "--rapid-seeks"
                            | "--action-delay-ms"
                            | "--switch-device"
                            | "--switch-at-ms"
                            | "--stop-at-ms"
                            | "--poll-ms"
                            | "--volume"
                            | "--idle-ms"
                    );
                    if takes_value && i + 1 < rest.len() {
                        option_args.push(rest[i + 1].clone());
                        i += 1;
                    }
                } else if file.is_none() {
                    file = Some(PathBuf::from(arg));
                } else {
                    eprintln!("ERROR unexpected positional argument: {arg}");
                    return ExitCode::from(2);
                }
                i += 1;
            }
            let Some(file) = file else {
                eprintln!("ERROR --play requires a WAV/audio file path");
                return ExitCode::from(2);
            };
            cmd_play(&option_args, file)
        }
        "-h" | "--help" => {
            usage();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("ERROR unknown command: {other}");
            usage();
            ExitCode::from(2)
        }
    }
}
