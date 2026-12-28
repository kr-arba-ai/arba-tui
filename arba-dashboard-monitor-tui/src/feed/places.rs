//! 날씨를 보여줄 도시 목록과, USGS 영어 지명을 한국어로 읽기 쉽게 바꾸는 표.

pub struct City {
    pub name: &'static str,
    pub lat: f32,
    pub lon: f32,
}

const fn city(name: &'static str, lat: f32, lon: f32) -> City {
    City { name, lat, lon }
}

/// 앞에 있을수록 지구본 이름표가 우선한다.
pub const CITIES: [City; 40] = [
    city("서울", 37.57, 126.98),
    city("부산", 35.18, 129.08),
    city("제주", 33.50, 126.53),
    city("도쿄", 35.68, 139.69),
    city("베이징", 39.90, 116.41),
    city("상하이", 31.23, 121.47),
    city("타이베이", 25.03, 121.57),
    city("홍콩", 22.32, 114.17),
    city("마닐라", 14.60, 120.98),
    city("방콕", 13.76, 100.50),
    city("싱가포르", 1.35, 103.82),
    city("자카르타", -6.21, 106.85),
    city("델리", 28.61, 77.21),
    city("뭄바이", 19.08, 72.88),
    city("두바이", 25.20, 55.27),
    city("이스탄불", 41.01, 28.98),
    city("모스크바", 55.76, 37.62),
    city("야쿠츠크", 62.03, 129.73),
    city("런던", 51.51, -0.13),
    city("파리", 48.86, 2.35),
    city("베를린", 52.52, 13.41),
    city("로마", 41.90, 12.50),
    city("마드리드", 40.42, -3.70),
    city("레이캬비크", 64.15, -21.94),
    city("카이로", 30.04, 31.24),
    city("나이로비", -1.29, 36.82),
    city("라고스", 6.52, 3.38),
    city("케이프타운", -33.92, 18.42),
    city("시드니", -33.87, 151.21),
    city("퍼스", -31.95, 115.86),
    city("오클랜드", -36.85, 174.76),
    city("호놀룰루", 21.31, -157.86),
    city("앵커리지", 61.22, -149.90),
    city("로스앤젤레스", 34.05, -118.24),
    city("시카고", 41.88, -87.63),
    city("뉴욕", 40.71, -74.01),
    city("멕시코시티", 19.43, -99.13),
    city("리마", -12.05, -77.04),
    city("상파울루", -23.55, -46.63),
    city("부에노스아이레스", -34.60, -58.38),
];

const REGIONS: &[(&str, &str)] = &[
    ("South Korea", "한국"), ("North Korea", "북한"), ("Japan", "일본"), ("Japan region", "일본"),
    ("China", "중국"), ("Taiwan", "대만"), ("Philippines", "필리핀"), ("Indonesia", "인도네시아"),
    ("Papua New Guinea", "파푸아뉴기니"), ("Solomon Islands", "솔로몬 제도"), ("Vanuatu", "바누아투"),
    ("Fiji", "피지"), ("Tonga", "통가"), ("New Zealand", "뉴질랜드"), ("New Caledonia", "누벨칼레도니"),
    ("Australia", "호주"), ("India", "인도"), ("Nepal", "네팔"), ("Bangladesh", "방글라데시"),
    ("Pakistan", "파키스탄"), ("Afghanistan", "아프가니스탄"), ("Tajikistan", "타지키스탄"),
    ("Kyrgyzstan", "키르기스스탄"), ("Kazakhstan", "카자흐스탄"), ("Uzbekistan", "우즈베키스탄"),
    ("Burma (Myanmar)", "미얀마"), ("Myanmar", "미얀마"), ("Thailand", "태국"), ("Vietnam", "베트남"),
    ("Mongolia", "몽골"), ("Russia", "러시아"), ("Iran", "이란"), ("Iraq", "이라크"), ("Turkey", "튀르키예"),
    ("Greece", "그리스"), ("Italy", "이탈리아"), ("Albania", "알바니아"), ("Romania", "루마니아"),
    ("Spain", "스페인"), ("Portugal", "포르투갈"), ("France", "프랑스"), ("Iceland", "아이슬란드"),
    ("Ethiopia", "에티오피아"), ("Morocco", "모로코"), ("Algeria", "알제리"), ("Tanzania", "탄자니아"),
    ("Mexico", "멕시코"), ("Guatemala", "과테말라"), ("El Salvador", "엘살바도르"), ("Nicaragua", "니카라과"),
    ("Honduras", "온두라스"), ("Costa Rica", "코스타리카"), ("Panama", "파나마"), ("Colombia", "콜롬비아"),
    ("Venezuela", "베네수엘라"), ("Ecuador", "에콰도르"), ("Peru", "페루"), ("Bolivia", "볼리비아"),
    ("Chile", "칠레"), ("Argentina", "아르헨티나"), ("Brazil", "브라질"), ("Cuba", "쿠바"), ("Haiti", "아이티"),
    ("Dominican Republic", "도미니카공화국"), ("Puerto Rico", "푸에르토리코"),
    ("U.S. Virgin Islands", "미국령 버진아일랜드"), ("Guam", "괌"), ("Northern Mariana Islands", "북마리아나"),
    ("Alaska", "알래스카"), ("Hawaii", "하와이"), ("CA", "캘리포니아"), ("California", "캘리포니아"),
    ("Nevada", "네바다"), ("Oregon", "오리건"), ("Washington", "워싱턴주"), ("Texas", "텍사스"),
    ("Oklahoma", "오클라호마"), ("Kansas", "캔자스"), ("New Mexico", "뉴멕시코"), ("Utah", "유타"),
    ("Idaho", "아이다호"), ("Montana", "몬태나"), ("Wyoming", "와이오밍"), ("Canada", "캐나다"),
];

/// "130 km S of Kokopo, Papua New Guinea" 를 "파푸아뉴기니 Kokopo 남쪽 130km" 로 바꾼다.
/// 형식이 다르거나 표에 없는 이름은 원문을 살린다.
pub fn korean(place: &str) -> String {
    let (spot, region) = match place.rsplit_once(", ") {
        Some((spot, region)) => (spot, region),
        None => ("", place),
    };
    let region = REGIONS.iter().find(|(en, _)| *en == region).map_or(region, |(_, ko)| ko);
    if spot.is_empty() {
        return region.to_owned();
    }
    let parts: Vec<&str> = spot.splitn(5, ' ').collect();
    if let [km, "km", dir, "of", name] = parts[..]
        && !dir.is_empty()
        && dir.chars().all(|c| "NESW".contains(c))
    {
        return format!("{region} {name} {}쪽 {km}km", compass(dir));
    }
    format!("{region} {spot}")
}

fn compass(dir: &str) -> String {
    dir.chars()
        .map(|c| match c {
            'N' => '북',
            'E' => '동',
            'S' => '남',
            _ => '서',
        })
        .collect()
}

/// 바람이 불어 가는 방향의 화살표. `from`은 불어오는 방향(도).
pub fn arrow(from: f32) -> char {
    const TO: [char; 8] = ['↓', '↙', '←', '↖', '↑', '↗', '→', '↘'];
    TO[((from.rem_euclid(360.0) + 22.5) / 45.0) as usize % 8]
}

/// WMO 날씨 코드
pub fn condition(code: u8) -> &'static str {
    match code {
        0 => "맑음",
        1 => "대체로 맑음",
        2 => "구름 조금",
        3 => "흐림",
        45 | 48 => "안개",
        51..=55 => "이슬비",
        56 | 57 | 66 | 67 => "어는 비",
        61 => "약한 비",
        63 => "비",
        65 => "강한 비",
        71 => "약한 눈",
        73 | 77 => "눈",
        75 => "강한 눈",
        80..=82 => "소나기",
        85 | 86 => "소낙눈",
        95 => "뇌우",
        96 | 99 => "우박 뇌우",
        _ => "알 수 없음",
    }
}

pub fn storm_name(title: &str) -> String {
    for (en, ko) in [
        ("Super Typhoon", "슈퍼태풍"),
        ("Typhoon", "태풍"),
        ("Hurricane", "허리케인"),
        ("Tropical Storm", "열대폭풍"),
        ("Tropical Depression", "열대저압부"),
        ("Tropical Cyclone", "사이클론"),
    ] {
        if let Some(rest) = title.strip_prefix(en) {
            return format!("{ko}{rest}");
        }
    }
    title.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_names() {
        assert_eq!(korean("130 km S of Kokopo, Papua New Guinea"), "파푸아뉴기니 Kokopo 남쪽 130km");
        assert_eq!(korean("88 km SE of Shinmachi, Japan"), "일본 Shinmachi 남동쪽 88km");
        assert_eq!(korean("17 km NNE of La Paz City, Bolivia"), "볼리비아 La Paz City 북북동쪽 17km");
        assert_eq!(korean("south of the Fiji Islands"), "south of the Fiji Islands");
        assert_eq!(korean("western Xizang"), "western Xizang");
        assert_eq!(korean("Near Rome, Italy"), "이탈리아 Near Rome");
        assert_eq!(korean(""), "");
    }

    #[test]
    fn wind_arrow_points_downwind() {
        assert_eq!(arrow(0.0), '↓');
        assert_eq!(arrow(270.0), '→');
        assert_eq!(arrow(359.0), '↓');
        assert_eq!(arrow(225.0), '↗');
    }

    #[test]
    fn storms() {
        assert_eq!(storm_name("Tropical Cyclone 08P"), "사이클론 08P");
        assert_eq!(storm_name("Super Typhoon Rai"), "슈퍼태풍 Rai");
    }
}
