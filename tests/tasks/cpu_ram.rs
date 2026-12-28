use deskkeep::tasks::{
    CpuDisplayMode, display_cpu_pct, format_cpu_value, format_mem_mb, format_ram_pct,
    ram_pct_of_total,
};

#[test]
fn cpu_display_mode_toggles_between_relative_and_absolute() {
    assert_eq!(CpuDisplayMode::Relative.label(), "Rel");
    assert_eq!(CpuDisplayMode::Absolute.label(), "Abs");
    assert_eq!(CpuDisplayMode::Relative.toggle(), CpuDisplayMode::Absolute);
    assert_eq!(CpuDisplayMode::Absolute.toggle(), CpuDisplayMode::Relative);
}

#[test]
fn relative_and_absolute_cpu_scale_correctly_across_cores() {
    // 59.5% raw (one thread ~60% of 1 core) on 8 cores => 7.4% total machine CPU
    let rel = display_cpu_pct(Some(59.5), 8, CpuDisplayMode::Relative).unwrap();
    assert!((rel - 7.4375).abs() < 0.01);
    assert_eq!(format_cpu_value(Some(59.5), 8, CpuDisplayMode::Relative), "7.4%");
    assert_eq!(format_cpu_value(Some(59.5), 8, CpuDisplayMode::Absolute), "59.5%");

    // Multi-threaded 240% on 4 cores => 60.0% Rel vs 240% Abs
    assert_eq!(format_cpu_value(Some(240.0), 4, CpuDisplayMode::Relative), "60.0%");
    assert_eq!(format_cpu_value(Some(240.0), 4, CpuDisplayMode::Absolute), "240%");

    // Zero cores guard falls back to 1 core
    assert_eq!(format_cpu_value(Some(50.0), 0, CpuDisplayMode::Relative), "50.0%");

    // Missing CPU value renders em-dash in both modes
    assert_eq!(format_cpu_value(None, 8, CpuDisplayMode::Relative), "—");
    assert_eq!(format_cpu_value(None, 8, CpuDisplayMode::Absolute), "—");

    // Relative clamps to 100% max
    assert_eq!(display_cpu_pct(Some(999.0), 4, CpuDisplayMode::Relative), Some(100.0));
}

#[test]
fn ram_pct_calculates_relative_share_of_actual_ram() {
    assert!((ram_pct_of_total(1024.0, 8192).unwrap() - 12.5).abs() < 0.01);
    assert_eq!(format_ram_pct(1024.0, 8192), "12.5%");
    assert_eq!(format_ram_pct(512.0, 16384), "3.1%");
    assert_eq!(format_ram_pct(9000.0, 8192), "100.0%");

    // Zero total RAM guard prevents NaN/Inf
    assert_eq!(ram_pct_of_total(512.0, 0), None);
    assert_eq!(format_ram_pct(512.0, 0), "—");
}

#[test]
fn mem_mb_formats_megabytes_and_gigabytes() {
    assert_eq!(format_mem_mb(415.2), "415M");
    assert_eq!(format_mem_mb(1023.4), "1023M");
    assert_eq!(format_mem_mb(1024.0), "1.0G");
    assert_eq!(format_mem_mb(2560.0), "2.5G");
}
