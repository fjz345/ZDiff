use std::{cmp::Ordering, fmt, time::SystemTime};

use crate::folder::tree_tolerance::SideMeta;

const ZONE_SUFFIX: &str = if cfg!(windows) { "" } else { " UTC" };

pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn size_delta_text(from: u64, to: u64) -> Option<String> {
    let sign = match to.cmp(&from) {
        Ordering::Less => '-',
        Ordering::Equal => return None,
        Ordering::Greater => '+',
    };
    Some(format!("{sign}{}", size_text(from.abs_diff(to))))
}

pub fn date_text(time: SystemTime) -> Option<String> {
    local_civil(time).map(|civil| format!("{civil}{ZONE_SUFFIX}"))
}

pub fn meta_line(meta: SideMeta, against: Option<SideMeta>) -> String {
    let mut line = size_text(meta.size);
    if let Some(delta) = against.and_then(|against| size_delta_text(against.size, meta.size)) {
        line.push_str(&format!(" ({delta})"));
    }
    if let Some(date) = meta.modified.and_then(date_text) {
        line.push_str(&format!(" · {date}"));
        let age = against
            .and_then(|against| against.modified)
            .and_then(|against| match meta.modified?.cmp(&against) {
                Ordering::Less => Some("older"),
                Ordering::Equal => None,
                Ordering::Greater => Some("newer"),
            });
        if let Some(age) = age {
            line.push_str(&format!(" ({age})"));
        }
    }
    line
}

pub fn pair_meta_lines(metas: [Option<SideMeta>; 2], delta_side: usize) -> [Option<String>; 2] {
    let other = metas[1 - delta_side];
    [0, 1].map(|side| {
        let against = if side == delta_side { other } else { None };
        metas[side].map(|meta| meta_line(meta, against))
    })
}

#[derive(Debug, PartialEq)]
struct Civil {
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
}

impl fmt::Display for Civil {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            year,
            month,
            day,
            hour,
            minute,
        } = self;
        write!(f, "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
    }
}

#[cfg(windows)]
fn local_civil(time: SystemTime) -> Option<Civil> {
    zone_civil(time, None)
}

#[cfg(not(windows))]
fn local_civil(time: SystemTime) -> Option<Civil> {
    utc_civil(time)
}

#[cfg(windows)]
fn zone_civil(
    time: SystemTime,
    zone: Option<&windows::Win32::System::Time::TIME_ZONE_INFORMATION>,
) -> Option<Civil> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    let since_epoch = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let ticks = u64::try_from(since_epoch.as_nanos() / 100)
        .ok()?
        .checked_add(UNIX_EPOCH_TICKS)?;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: every pointer is to a live local or to `zone`, which outlives the call.
    unsafe {
        FileTimeToSystemTime(&file_time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(zone.map(|zone| zone as *const _), &utc, &mut local)
            .ok()?;
    }
    Some(Civil {
        year: local.wYear,
        month: local.wMonth,
        day: local.wDay,
        hour: local.wHour,
        minute: local.wMinute,
    })
}

#[cfg(any(not(windows), test))]
fn utc_civil(time: SystemTime) -> Option<Civil> {
    // Howard Hinnant's civil_from_days, for days since 1970 only.
    let secs = time.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    let days_since_0300_03_01 = secs / 86_400 + 719_468;
    let era = days_since_0300_03_01 / 146_097;
    let day_of_era = days_since_0300_03_01 % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = era * 400 + year_of_era + u64::from(month <= 2);
    let second_of_day = secs % 86_400;
    Some(Civil {
        year: u16::try_from(year).ok()?,
        month: month as u16,
        day: (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u16,
        hour: (second_of_day / 3600) as u16,
        minute: (second_of_day % 3600 / 60) as u16,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn meta(size: u64, modified: Option<u64>) -> SideMeta {
        SideMeta {
            size,
            modified: modified.map(at),
        }
    }

    #[test]
    fn sizes_switch_unit_at_1024_and_stop_at_terabytes() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1024), "1.0 KB");
        assert_eq!(size_text(12_595), "12.3 KB");
        assert_eq!(size_text(1024 * 1024 - 1), "1024.0 KB");
        assert_eq!(size_text(1 << 20), "1.0 MB");
        assert_eq!(size_text(1 << 40), "1.0 TB");
        assert_eq!(size_text(2048 << 40), "2048.0 TB");
    }

    #[test]
    fn a_size_delta_is_signed_and_absent_for_equal_sizes() {
        assert_eq!(size_delta_text(12_595, 12_390).as_deref(), Some("-205 B"));
        assert_eq!(size_delta_text(1024, 3072).as_deref(), Some("+2.0 KB"));
        assert_eq!(size_delta_text(7, 7), None);
    }

    #[test]
    fn utc_dates_match_known_calendar_days() {
        let utc = |secs| utc_civil(at(secs)).unwrap().to_string();
        assert_eq!(utc(0), "1970-01-01 00:00");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00");
        assert_eq!(utc(1_600_000_000), "2020-09-13 12:26");
        assert_eq!(utc(1_704_067_199), "2023-12-31 23:59");
        assert_eq!(utc(1_709_164_800), "2024-02-29 00:00");
        assert_eq!(utc(4_107_542_400), "2100-03-01 00:00");
    }

    #[test]
    fn times_before_1970_have_no_date() {
        let before = SystemTime::UNIX_EPOCH - Duration::from_secs(60);
        assert_eq!(utc_civil(before), None);
        assert_eq!(date_text(before), None);
    }

    #[cfg(windows)]
    fn fixed_zone(bias_minutes: i32) -> windows::Win32::System::Time::TIME_ZONE_INFORMATION {
        windows::Win32::System::Time::TIME_ZONE_INFORMATION {
            Bias: bias_minutes,
            ..Default::default()
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_zone_without_daylight_saving_shifts_by_its_bias() {
        let utc_plus_one = fixed_zone(-60);
        let local = zone_civil(at(1_600_000_000), Some(&utc_plus_one)).unwrap();
        assert_eq!(local.to_string(), "2020-09-13 13:26");
        let utc_minus_five_thirty = fixed_zone(330);
        let local = zone_civil(at(1_704_067_199), Some(&utc_minus_five_thirty)).unwrap();
        assert_eq!(local.to_string(), "2023-12-31 18:29");
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_conversion_in_utc_agrees_with_the_calendar_math() {
        let utc = fixed_zone(0);
        for secs in (0..4_200_000_000u64).step_by(7_919_993) {
            assert_eq!(
                zone_civil(at(secs), Some(&utc)),
                utc_civil(at(secs)),
                "{secs} s"
            );
        }
    }

    #[test]
    fn a_side_reads_size_then_date() {
        let line = meta_line(meta(12_595, Some(1_600_000_000)), None);
        let date = date_text(at(1_600_000_000)).unwrap();
        assert_eq!(line, format!("12.3 KB · {date}"));
        assert_eq!(meta_line(meta(12_595, None), None), "12.3 KB");
    }

    #[test]
    fn a_side_names_its_size_delta_and_age_against_the_other() {
        let date = date_text(at(1_600_000_600)).unwrap();
        let newer_smaller = meta_line(
            meta(12_390, Some(1_600_000_600)),
            Some(meta(12_595, Some(1_600_000_000))),
        );
        assert_eq!(newer_smaller, format!("12.1 KB (-205 B) · {date} (newer)"));
        let older = meta_line(
            meta(10, Some(1_600_000_000)),
            Some(meta(10, Some(1_600_000_600))),
        );
        let older_date = date_text(at(1_600_000_000)).unwrap();
        assert_eq!(older, format!("10 B · {older_date} (older)"));
        let same = meta(10, Some(1_600_000_000));
        assert_eq!(meta_line(same, Some(same)), meta_line(same, None));
        let undated = meta_line(meta(10, None), Some(meta(10, Some(1_600_000_000))));
        assert_eq!(undated, "10 B");
    }

    #[test]
    fn a_pair_shows_the_delta_on_one_side_only() {
        let left = meta(1024, Some(1_600_000_000));
        let right = meta(2048, Some(1_600_000_000));
        let [l, r] = pair_meta_lines([Some(left), Some(right)], 1);
        assert_eq!(l.as_deref(), Some(meta_line(left, None).as_str()));
        assert_eq!(r.as_deref(), Some(meta_line(right, Some(left)).as_str()));
        let [l, r] = pair_meta_lines([Some(left), Some(right)], 0);
        assert_eq!(l.as_deref(), Some(meta_line(left, Some(right)).as_str()));
        assert_eq!(r.as_deref(), Some(meta_line(right, None).as_str()));
        assert_eq!(
            pair_meta_lines([None, Some(right)], 1),
            [None, Some(meta_line(right, None))]
        );
    }
}
