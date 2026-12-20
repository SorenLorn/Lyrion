//! M2-A Windows output POC CLI (`cargo run -p lyrion-audio --bin m2a-poc -- ...`).
//!
//! This is a verification harness, not product code. It does not decode audio,
//! does not touch Symphonia, and does not expose any frontend/Tauri surface.

use std::time::{Duration, Instant};

use lyrion_audio::{
    list_output_devices, open_tone_stream, wait_with_error_watch, ConfigRequest, PocError,
    PocErrorKind, PocOutput, SampleFormatKind, ToneSpec,
};

#[derive(Debug, Default)]
struct Args {
    list: bool,
    play: bool,
    matrix: bool,
    error_tests: bool,
    cycles: Option<u32>,
    duration_ms: Option<u64>,
    idle_ms: u64,
    max_configs: usize,
    device: Option<String>,
    rate: Option<u32>,
    channels: Option<u16>,
    format: Option<SampleFormatKind>,
    freq: f64,
    amplitude: f32,
}

fn usage() {
    println!(
        "m2a-poc — Lyrion M2-A CPAL WASAPI shared output POC\n\
         Usage: m2a-poc [--list] [--play] [--matrix] [--error-tests] [--cycles N]\n\
         \x20  [--device <id-or-name-substring>] [--rate <hz>] [--channels <n>]\n\
         \x20  [--format <f32|i16|u16|i24|u24|i32|f64|...>] [--freq <hz>] [--amplitude <0..1>]\n\
         \x20  [--duration-ms <ms>] [--idle-ms <ms>] [--max-configs <n>]\n\
         Modes: --list enumerates devices/configs; --play outputs a test tone (default);\n\
         --matrix tries distinct reported configs; --cycles N repeats start/stop;\n\
         --error-tests checks invalid device/config error paths."
    );
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        freq: 440.0,
        amplitude: 0.15,
        max_configs: 12,
        ..Default::default()
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut next = |name: &str| -> Result<String, String> {
            it.next().ok_or_else(|| format!("missing value for {name}"))
        };
        match arg.as_str() {
            "--list" => args.list = true,
            "--play" => args.play = true,
            "--matrix" => args.matrix = true,
            "--error-tests" => args.error_tests = true,
            "--help" | "-h" => {
                usage();
                std::process::exit(0);
            }
            "--cycles" => {
                let v = next("--cycles")?;
                args.cycles = Some(
                    v.parse::<u32>()
                        .map_err(|_| "--cycles requires a positive integer".to_string())?,
                );
            }
            "--duration-ms" => {
                let v = next("--duration-ms")?;
                args.duration_ms = Some(
                    v.parse::<u64>()
                        .map_err(|_| "--duration-ms requires an integer".to_string())?,
                );
            }
            "--max-configs" => {
                let v = next("--max-configs")?;
                args.max_configs = v
                    .parse::<usize>()
                    .map_err(|_| "--max-configs requires an integer".to_string())?;
            }
            "--idle-ms" => {
                let v = next("--idle-ms")?;
                args.idle_ms = v
                    .parse::<u64>()
                    .map_err(|_| "--idle-ms requires an integer".to_string())?;
            }
            "--device" => args.device = Some(next("--device")?),
            "--rate" => {
                let v = next("--rate")?;
                args.rate = Some(
                    v.parse::<u32>()
                        .map_err(|_| "--rate requires an integer".to_string())?,
                );
            }
            "--channels" => {
                let v = next("--channels")?;
                args.channels = Some(
                    v.parse::<u16>()
                        .map_err(|_| "--channels requires an integer".to_string())?,
                );
            }
            "--format" => {
                let v = next("--format")?;
                args.format = Some(
                    SampleFormatKind::parse(&v)
                        .ok_or_else(|| format!("unsupported --format '{v}'"))?,
                );
            }
            "--freq" => {
                let v = next("--freq")?;
                args.freq = v
                    .parse::<f64>()
                    .map_err(|_| "--freq requires a number".to_string())?;
            }
            "--amplitude" => {
                let v = next("--amplitude")?;
                args.amplitude = v
                    .parse::<f32>()
                    .map_err(|_| "--amplitude requires a number".to_string())?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(args)
}

fn request_from(args: &Args) -> ConfigRequest {
    ConfigRequest {
        sample_rate: args.rate,
        channels: args.channels,
        sample_format: args.format,
    }
}

fn print_devices() -> Result<(), PocError> {
    let devices = list_output_devices()?;
    println!("DEVICE_COUNT {}", devices.len());
    for device in &devices {
        println!(
            "DEVICE index={} default={} id={:?} name={:?}",
            device.index, device.is_default, device.id, device.name
        );
        if let Some(cfg) = &device.default_config {
            println!("  DEFAULT_CONFIG {cfg}");
        } else {
            println!("  DEFAULT_CONFIG <none>");
        }
        for range in &device.supported_configs {
            println!("  SUPPORTED {range}");
        }
    }
    Ok(())
}

fn print_stats(prefix: &str, output: &PocOutput) {
    let stats = output.stats();
    let timings = output.timings();
    println!(
        "{prefix} config=\"{}\" callbacks={} frames_submitted={} max_callback_frames={} stream_errors={} internal_errors={} last_stream_error={:?}",
        output.config(),
        stats.callbacks,
        stats.frames_submitted,
        stats.max_callback_frames,
        stats.stream_errors,
        stats.internal_errors,
        stats.last_stream_error
    );
    println!(
        "{prefix} init_timings_ms device_select={:.3} config={:.3} build={:.3} play={:.3} total={:.3}",
        timings.device_select_ms,
        timings.config_ms,
        timings.build_ms,
        timings.play_ms,
        timings.total_ms
    );
}

fn run_play(args: &Args) -> i32 {
    let tone = match ToneSpec::new(args.freq, args.amplitude) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("INVALID_ARGUMENT {e}");
            return 2;
        }
    };
    let request = request_from(args);
    let duration_ms = args.duration_ms.unwrap_or(1200);
    println!("PROCESS pid={}", std::process::id());
    if args.idle_ms > 0 {
        std::thread::sleep(Duration::from_millis(args.idle_ms));
    }
    let start = Instant::now();
    let output = match open_tone_stream(args.device.as_deref(), &request, &tone) {
        Ok(o) => o,
        Err(e) => {
            println!(
                "PLAY_ERROR kind={:?} api_code={} message={}",
                e.kind(),
                e.api_code(),
                e.message()
            );
            return 1;
        }
    };
    println!(
        "STREAM_OPEN device_id={:?} device_name={:?} is_default_device={} buffer=default",
        output.device().id,
        output.device().name,
        output.is_default_device()
    );
    if args.duration_ms.is_none() && args.cycles.is_none() {
        // Default 1200 ms; explicit value used as-is.
    }
    let stats = wait_with_error_watch(&output, Duration::from_millis(duration_ms));
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    print_stats("PLAY_RESULT", &output);
    println!("PLAY_WALL_MS {:.1}", wall_ms);
    let success = stats.callbacks > 0 && stats.frames_submitted > 0;
    let faulted = stats.stream_errors > 0 || stats.internal_errors > 0;
    drop(output);
    println!("STREAM_DROPPED released=true");
    if success && !faulted {
        println!("PLAY_STATUS ok");
        0
    } else {
        println!("PLAY_STATUS failed");
        1
    }
}

fn run_cycles(args: &Args) -> i32 {
    let count = args.cycles.unwrap_or(1);
    if count == 0 {
        eprintln!("INVALID_ARGUMENT --cycles must be > 0");
        return 2;
    }
    let tone = match ToneSpec::new(args.freq, args.amplitude) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("INVALID_ARGUMENT {e}");
            return 2;
        }
    };
    let request = request_from(args);
    let duration_ms = args.duration_ms.unwrap_or(150);
    let total_start = Instant::now();
    let mut failures = 0u32;
    for i in 0..count {
        let output = match open_tone_stream(args.device.as_deref(), &request, &tone) {
            Ok(o) => o,
            Err(e) => {
                println!(
                    "CYCLE {i} ERROR kind={:?} message={}",
                    e.kind(),
                    e.message()
                );
                failures += 1;
                continue;
            }
        };
        let _ = wait_with_error_watch(&output, Duration::from_millis(duration_ms));
        let stats = output.stats();
        let faulted = stats.stream_errors > 0 || stats.internal_errors > 0;
        let ok = stats.callbacks > 0 && stats.frames_submitted > 0 && !faulted;
        if !ok {
            failures += 1;
        }
        println!(
            "CYCLE {i} status={} callbacks={} frames={} max_cb_frames={} stream_errors={} internal_errors={} init_ms={:.3}",
            if ok { "ok" } else { "failed" },
            stats.callbacks,
            stats.frames_submitted,
            stats.max_callback_frames,
            stats.stream_errors,
            stats.internal_errors,
            output.timings().total_ms
        );
        output.stop();
    }
    println!(
        "CYCLES_RESULT total={} failures={} wall_ms={:.1}",
        count,
        failures,
        total_start.elapsed().as_secs_f64() * 1000.0
    );
    if failures == 0 {
        0
    } else {
        1
    }
}

fn unique_matrix_configs(
    device: &lyrion_audio::PocDeviceInfo,
    limit: usize,
) -> Vec<lyrion_audio::PocStreamConfig> {
    let mut configs: Vec<lyrion_audio::PocStreamConfig> = Vec::new();
    if let Some(default) = &device.default_config {
        configs.push(default.clone());
    }
    for range in &device.supported_configs {
        // Prefer standard rates over the lowest rate in the range so the matrix
        // exercises musically/engine-relevant configurations first.
        let rate = if range.sample_rate_min <= 48_000 && 48_000 <= range.sample_rate_max {
            48_000
        } else if range.sample_rate_min <= 44_100 && 44_100 <= range.sample_rate_max {
            44_100
        } else if let Some(default) = &device.default_config {
            if range.sample_rate_min <= default.sample_rate
                && default.sample_rate <= range.sample_rate_max
            {
                default.sample_rate
            } else {
                range.sample_rate_min
            }
        } else {
            range.sample_rate_min
        };
        let cfg = lyrion_audio::PocStreamConfig {
            sample_format: range.sample_format,
            channels: range.channels,
            sample_rate: rate,
        };
        if !configs.contains(&cfg) {
            configs.push(cfg);
        }
        if configs.len() >= limit {
            break;
        }
    }
    configs.truncate(limit);
    configs
}

fn run_matrix(args: &Args) -> i32 {
    let tone = match ToneSpec::new(args.freq, args.amplitude) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("INVALID_ARGUMENT {e}");
            return 2;
        }
    };
    let devices = match list_output_devices() {
        Ok(d) => d,
        Err(e) => {
            println!("MATRIX_ERROR kind={:?} message={}", e.kind(), e.message());
            return 1;
        }
    };
    let selected = match args.device.as_deref() {
        Some(sel) => devices.iter().find(|d| {
            d.id.eq_ignore_ascii_case(sel)
                || d.name.eq_ignore_ascii_case(sel)
                || d.name
                    .to_ascii_lowercase()
                    .contains(&sel.to_ascii_lowercase())
        }),
        None => devices
            .iter()
            .find(|d| d.is_default)
            .or_else(|| devices.first()),
    };
    let Some(device) = selected else {
        println!("MATRIX_ERROR kind=NoOutputDevice message=no output device available");
        return 1;
    };
    let configs = unique_matrix_configs(device, args.max_configs.max(1));
    let duration_ms = args.duration_ms.unwrap_or(150);
    println!(
        "MATRIX_DEVICE id={:?} name={:?} configs={}",
        device.id,
        device.name,
        configs.len()
    );
    let mut ok_count = 0usize;
    let mut fail_count = 0usize;
    for (idx, cfg) in configs.iter().enumerate() {
        let request = ConfigRequest {
            sample_rate: Some(cfg.sample_rate),
            channels: Some(cfg.channels),
            sample_format: Some(cfg.sample_format),
        };
        match open_tone_stream(Some(&device.id), &request, &tone) {
            Ok(output) => {
                let _ = wait_with_error_watch(&output, Duration::from_millis(duration_ms));
                let stats = output.stats();
                let faulted = stats.stream_errors > 0 || stats.internal_errors > 0;
                let ok = stats.callbacks > 0 && stats.frames_submitted > 0 && !faulted;
                if ok {
                    ok_count += 1;
                } else {
                    fail_count += 1;
                }
                println!(
                    "MATRIX {idx} status={} config=\"{}\" callbacks={} frames={} stream_errors={} internal_errors={} init_ms={:.3}",
                    if ok { "ok" } else { "failed" },
                    output.config(),
                    stats.callbacks,
                    stats.frames_submitted,
                    stats.stream_errors,
                    stats.internal_errors,
                    output.timings().total_ms
                );
                output.stop();
            }
            Err(e) => {
                fail_count += 1;
                println!(
                    "MATRIX {idx} status=error config=\"{}\" kind={:?} message={}",
                    cfg,
                    e.kind(),
                    e.message()
                );
            }
        }
    }
    println!(
        "MATRIX_RESULT ok={} failed={} total={}",
        ok_count,
        fail_count,
        configs.len()
    );
    if fail_count == 0 {
        0
    } else {
        1
    }
}

fn run_error_tests(args: &Args) -> i32 {
    let tone = match ToneSpec::new(args.freq, args.amplitude) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("INVALID_ARGUMENT {e}");
            return 2;
        }
    };
    let mut failures = 0u32;

    match open_tone_stream(
        Some("__lyrion_device_that_does_not_exist__"),
        &ConfigRequest::default(),
        &tone,
    ) {
        Err(e) if e.kind() == PocErrorKind::DeviceNotFound => {
            println!(
                "ERROR_TEST not_found ok kind={:?} message={}",
                e.kind(),
                e.message()
            );
        }
        Ok(_) => {
            failures += 1;
            println!("ERROR_TEST not_found failed (unexpected success)");
        }
        Err(e) => {
            failures += 1;
            println!(
                "ERROR_TEST not_found unexpected kind={:?} message={}",
                e.kind(),
                e.message()
            );
        }
    }

    let bad_rate = ConfigRequest {
        sample_rate: Some(12_345),
        ..Default::default()
    };
    match open_tone_stream(args.device.as_deref(), &bad_rate, &tone) {
        Err(e)
            if matches!(
                e.kind(),
                PocErrorKind::UnsupportedConfig | PocErrorKind::NoOutputDevice
            ) =>
        {
            println!(
                "ERROR_TEST unsupported_config ok kind={:?} message={}",
                e.kind(),
                e.message()
            );
        }
        Ok(_) => {
            failures += 1;
            println!("ERROR_TEST unsupported_config failed (unexpected success)");
        }
        Err(e) => {
            failures += 1;
            println!(
                "ERROR_TEST unsupported_config unexpected kind={:?} message={}",
                e.kind(),
                e.message()
            );
        }
    }

    if failures == 0 {
        println!("ERROR_TESTS_RESULT ok");
        0
    } else {
        println!("ERROR_TESTS_RESULT failures={failures}");
        1
    }
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("INVALID_ARGUMENT {e}");
            usage();
            std::process::exit(2);
        }
    };

    let explicit_mode =
        args.list || args.play || args.matrix || args.error_tests || args.cycles.is_some();
    let mut worst_exit = 0;

    if args.list {
        match print_devices() {
            Ok(()) => {}
            Err(e) => {
                println!("LIST_ERROR kind={:?} message={}", e.kind(), e.message());
                worst_exit = worst_exit.max(1);
            }
        }
    }
    if args.error_tests {
        worst_exit = worst_exit.max(run_error_tests(&args));
    }
    if args.matrix {
        worst_exit = worst_exit.max(run_matrix(&args));
    }
    if let Some(_cycles) = args.cycles {
        worst_exit = worst_exit.max(run_cycles(&args));
    }
    if args.play || !explicit_mode {
        worst_exit = worst_exit.max(run_play(&args));
    }
    std::process::exit(worst_exit);
}
