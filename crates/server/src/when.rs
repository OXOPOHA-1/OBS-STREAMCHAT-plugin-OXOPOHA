//! Local date and time for file names and reports, without a time-zone database.

use std::path::{Path, PathBuf};

/// Calendar fields of a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Converts seconds since the Unix epoch to UTC calendar fields.
pub fn civil_utc(unix_secs: i64) -> Civil {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400) as u32;
    // Days-to-civil conversion for the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    Civil { year, month, day, hour: secs / 3600, minute: secs % 3600 / 60, second: secs % 60 }
}

/// The current local time (UTC where the local zone cannot be read).
pub fn local_now() -> Civil {
    #[cfg(windows)]
    {
        let mut st = windows_sys::Win32::Foundation::SYSTEMTIME {
            wYear: 0,
            wMonth: 0,
            wDayOfWeek: 0,
            wDay: 0,
            wHour: 0,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        };
        // SAFETY: GetLocalTime only writes the structure it is given.
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
        Civil {
            year: i32::from(st.wYear),
            month: u32::from(st.wMonth),
            day: u32::from(st.wDay),
            hour: u32::from(st.wHour),
            minute: u32::from(st.wMinute),
            second: u32::from(st.wSecond),
        }
    }
    #[cfg(not(windows))]
    {
        civil_utc(unix_now())
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// How many minutes the local time is ahead of UTC right now.
pub fn zone() -> i32 {
    ahead(local_now(), civil_utc(unix_now()))
}

fn ahead(here: Civil, there: Civil) -> i32 {
    // They are a day apart at most.
    let days = match (here.year, here.month, here.day).cmp(&(there.year, there.month, there.day)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    let minutes = |c: Civil| (c.hour * 60 + c.minute) as i32;
    let apart = days * 24 * 60 + minutes(here) - minutes(there);
    // The two were read one after the other; every zone is a multiple of a quarter of an hour away.
    (apart as f32 / 15.0).round() as i32 * 15
}

/// `YYYYMMDD-HHMMSS`, for file names.
pub fn local_stamp() -> String {
    let c = local_now();
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", c.year, c.month, c.day, c.hour, c.minute, c.second)
}

/// `<dir>/<stem>-<stamp><ext>`, with `-2`, `-3`… added while that name is taken.
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let stamp = local_stamp();
    let first = dir.join(format!("{stem}-{stamp}{ext}"));
    if !first.exists() {
        return first;
    }
    (2u32..).map(|n| dir.join(format!("{stem}-{stamp}-{n}{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_conversion() {
        assert_eq!(civil_utc(0), Civil { year: 1970, month: 1, day: 1, hour: 0, minute: 0, second: 0 });
        assert_eq!(civil_utc(1_796_378_400), Civil { year: 2026, month: 12, day: 4, hour: 10, minute: 0, second: 0 });
        assert_eq!(civil_utc(951_782_399), Civil { year: 2000, month: 2, day: 28, hour: 23, minute: 59, second: 59 });
        assert_eq!(civil_utc(951_868_800).day, 1);
        assert_eq!(local_stamp().len(), 15);
    }

    #[test]
    fn distance_of_the_local_time() {
        let noon = civil_utc(1_796_378_400);
        assert_eq!(ahead(Civil { hour: 12, ..noon }, noon), 120);
        assert_eq!(ahead(Civil { hour: 15, minute: 45, ..noon }, noon), 345);
        assert_eq!(ahead(Civil { hour: 6, minute: 29, ..noon }, noon), -210, "a minute passed in between");
        let evening = civil_utc(951_782_399);
        assert_eq!(ahead(Civil { month: 2, day: 29, hour: 1, minute: 0, ..evening }, evening), 60);
        let night = civil_utc(1_704_067_200);
        assert_eq!(ahead(Civil { year: 2023, month: 12, day: 31, hour: 19, ..night }, night), -300);
        assert!((-12 * 60..=14 * 60).contains(&zone()));
    }
}
