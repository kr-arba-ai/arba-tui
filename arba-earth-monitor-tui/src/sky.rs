//! 지구 전체 날씨 격자와 태양 위치.

/// 10도 간격 위도 줄. 극에 가까울수록 지점을 줄여 요청 수를 아낀다.
const ROWS: usize = 17;
const STEP: f32 = 10.0;
const SOUTH: f32 = -80.0;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Air {
    pub temp: f32,
    /// mm
    pub rain: f32,
    /// 0~1
    pub cloud: f32,
    /// 동쪽, 북쪽으로 부는 바람(m/s)
    pub u: f32,
    pub v: f32,
}

impl Air {
    /// `from`은 바람이 불어오는 방향(도).
    pub fn new(temp: f32, rain: f32, cloud: f32, speed: f32, from: f32) -> Self {
        let (s, c) = from.to_radians().sin_cos();
        Self { temp, rain, cloud, u: -speed * s, v: -speed * c }
    }

    pub fn wind(&self) -> f32 {
        self.u.hypot(self.v)
    }

    fn lerp(a: Self, b: Self, t: f32) -> Self {
        let m = |a: f32, b: f32| a + (b - a) * t;
        Self {
            temp: m(a.temp, b.temp),
            rain: m(a.rain, b.rain),
            cloud: m(a.cloud, b.cloud),
            u: m(a.u, b.u),
            v: m(a.v, b.v),
        }
    }
}

#[derive(Clone)]
pub struct Grid {
    rows: Vec<Vec<Air>>,
    /// 천둥번개가 예보된 지점(위도, 경도)
    pub thunder: Vec<(f32, f32)>,
}

fn row_lat(row: usize) -> f32 {
    SOUTH + STEP * row as f32
}

fn row_len(row: usize) -> usize {
    (360.0 / STEP * row_lat(row).to_radians().cos()).round() as usize
}

/// 요청할 지점(위도, 경도)
pub fn points() -> Vec<(f32, f32)> {
    (0..ROWS)
        .flat_map(|r| {
            let n = row_len(r);
            (0..n).map(move |i| (row_lat(r), -180.0 + 360.0 * i as f32 / n as f32))
        })
        .collect()
}

impl Grid {
    /// `air`는 `points()`와 같은 순서
    pub fn new(air: Vec<(Air, u8)>) -> Option<Self> {
        let points = points();
        if air.len() != points.len() {
            return None;
        }
        let thunder = air.iter().zip(points).filter(|(a, _)| a.1 >= 95).map(|(_, p)| p).collect();
        let mut all = air.into_iter().map(|a| a.0);
        let rows = (0..ROWS).map(|r| all.by_ref().take(row_len(r)).collect()).collect();
        Some(Self { rows, thunder })
    }

    pub fn at(&self, lat: f32, lon: f32) -> Air {
        let r = ((lat - SOUTH) / STEP).clamp(0.0, (ROWS - 1) as f32);
        let low = (r as usize).min(ROWS - 2);
        let along = |row: &[Air]| {
            let x = (lon + 180.0).rem_euclid(360.0) / 360.0 * row.len() as f32;
            let i = x as usize;
            Air::lerp(row[i % row.len()], row[(i + 1) % row.len()], x - i as f32)
        };
        Air::lerp(along(&self.rows[low]), along(&self.rows[low + 1]), r - low as f32)
    }

    /// 면적을 고려한 평균 구름양(0~1). 줄마다 지점 수가 면적에 비례하므로 단순 평균이면 된다.
    pub fn cloudiness(&self) -> f32 {
        let (sum, n) = self.rows.iter().flatten().fold((0.0, 0.0), |(s, n), a| (s + a.cloud, n + 1.0));
        sum / n
    }

    pub fn strongest_wind(&self) -> f32 {
        self.rows.iter().flatten().map(Air::wind).fold(0.0, f32::max)
    }
}

/// 태양이 바로 위에 있는 곳의 위도와 경도(도). 오차는 0.1도 안팎이다.
pub fn subsolar(unix: f64) -> (f32, f32) {
    let days = unix / 86400.0 - 10957.5;
    let g = (357.529 + 0.98560028 * days).to_radians();
    let l = (280.459 + 0.98564736 * days + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()).to_radians();
    let tilt = 23.439f64.to_radians();
    let lat = (tilt.sin() * l.sin()).asin().to_degrees();
    let ra = (tilt.cos() * l.sin()).atan2(l.cos()).to_degrees();
    let spin = 280.46061837 + 360.98564736629 * days;
    (lat as f32, ((ra - spin + 180.0).rem_euclid(360.0) - 180.0) as f32)
}

#[cfg(test)]
pub fn sample_grid() -> Grid {
    let air = points()
        .iter()
        .enumerate()
        .map(|(i, &(lat, lon))| {
            let cloud = (lon.to_radians() * 3.0).sin() * 0.5 + 0.5;
            let code = if i % 50 == 0 { 95 } else { 3 };
            (Air::new(30.0 - lat.abs() * 0.7, cloud, cloud, 12.0, 270.0), code)
        })
        .collect();
    Grid::new(air).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_returns_its_own_points() {
        let air: Vec<_> = (0..points().len()).map(|i| (Air { temp: i as f32, ..Air::default() }, 0)).collect();
        let grid = Grid::new(air).unwrap();
        for (i, (lat, lon)) in points().into_iter().enumerate() {
            assert!((grid.at(lat, lon).temp - i as f32).abs() < 0.05, "{lat} {lon}");
        }
        // 극과 날짜변경선 밖도 읽을 수 있다.
        grid.at(90.0, 540.0);
        grid.at(-90.0, -180.0);
        assert!(Grid::new(vec![]).is_none());
        // 하루 요청 한도 계산(net.rs)의 근거
        assert!(points().len() < 430, "{}", points().len());
    }

    #[test]
    fn west_wind_blows_east() {
        let a = Air::new(0.0, 0.0, 0.0, 10.0, 270.0);
        assert!((a.u - 10.0).abs() < 1e-3 && a.v.abs() < 1e-3);
    }

    #[test]
    fn sun_position() {
        // 2026-06-21 12:00 UTC, 하지: 북회귀선 근처, 경도 0도 근처
        let (lat, lon) = subsolar(1_782_043_200.0);
        assert!((lat - 23.44).abs() < 0.1, "{lat}");
        assert!(lon.abs() < 1.5, "{lon}");
        // 2026-12-25 03:00 UTC(정오 KST): 남반구, 동경 135도 근처
        let (lat, lon) = subsolar(1_798_167_600.0);
        assert!((lat + 23.4).abs() < 0.2, "{lat}");
        assert!((lon - 135.0).abs() < 2.0, "{lon}");
    }
}
