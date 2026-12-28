//! Windows에서 읽는 값: 그래픽 어댑터 목록, 성능 카운터, 프로세스 이름. 모두 읽기만 한다.

use std::{collections::HashMap, mem::size_of};

use windows::{
    Win32::{
        Foundation::CloseHandle,
        Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Performance::{
                PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
                PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
                PdhGetFormattedCounterArrayW, PdhOpenQueryW,
            },
        },
    },
    core::{HSTRING, PCWSTR},
};

pub struct Adapter {
    pub name: String,
    /// 카운터 이름에 들어가는 모양 그대로의 식별자. 예: luid_0x00000000_0x0001021c
    pub luid: String,
    pub memory: u64,
}

/// 전용 메모리가 가장 큰 실제 그래픽 카드.
pub fn main_adapter() -> Option<Adapter> {
    let mut found = Vec::new();
    // SAFETY: DXGI가 돌려준 인터페이스만 쓰고, 목록 끝에서는 오류가 나와 멈춘다.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let Ok(d) = adapter.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            found.push(Adapter {
                name: from_wide(&d.Description),
                luid: format!(
                    "luid_0x{:08x}_0x{:08x}",
                    d.AdapterLuid.HighPart as u32, d.AdapterLuid.LowPart
                ),
                memory: d.DedicatedVideoMemory as u64,
            });
        }
    }
    found.into_iter().max_by_key(|a| a.memory)
}

pub fn process_names() -> HashMap<u32, String> {
    let mut names = HashMap::new();
    // SAFETY: 크기를 채운 구조체를 넘기고, 핸들은 끝에서 닫는다.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return names };
        let mut entry =
            PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            names.insert(entry.th32ProcessID, from_wide(&entry.szExeFile));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    names
}

fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end]).trim().to_owned()
}

/// 작업 관리자와 같은 출처인 GPU 성능 카운터.
pub struct Counters {
    query: PDH_HQUERY,
    engine: PDH_HCOUNTER,
    dedicated: PDH_HCOUNTER,
    adapter_dedicated: PDH_HCOUNTER,
    adapter_shared: PDH_HCOUNTER,
}

/// 인스턴스 이름(소문자)과 값.
pub type Values = Vec<(String, f64)>;

#[derive(Default)]
pub struct Sample {
    pub engine: Values,
    pub dedicated: Values,
    pub adapter_dedicated: Values,
    pub adapter_shared: Values,
}

impl Counters {
    pub fn open() -> Result<Self, String> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: 결과를 받을 변수의 주소를 넘긴다.
        check(unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) })?;
        // 여기서부터는 실패해도 Drop이 조회를 닫는다.
        let mut c = Self {
            query,
            engine: PDH_HCOUNTER::default(),
            dedicated: PDH_HCOUNTER::default(),
            adapter_dedicated: PDH_HCOUNTER::default(),
            adapter_shared: PDH_HCOUNTER::default(),
        };
        c.engine = c.add(r"\GPU Engine(*)\Utilization Percentage")?;
        c.dedicated = c.add(r"\GPU Process Memory(*)\Dedicated Usage")?;
        c.adapter_dedicated = c.add(r"\GPU Adapter Memory(*)\Dedicated Usage")?;
        c.adapter_shared = c.add(r"\GPU Adapter Memory(*)\Shared Usage")?;
        // 사용률은 두 번 모아야 나온다.
        // SAFETY: 방금 연 조회다.
        check(unsafe { PdhCollectQueryData(c.query) })?;
        Ok(c)
    }

    fn add(&self, path: &str) -> Result<PDH_HCOUNTER, String> {
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: 열린 조회와 0으로 끝나는 문자열을 넘긴다.
        check(unsafe { PdhAddEnglishCounterW(self.query, &HSTRING::from(path), 0, &mut counter) })?;
        Ok(counter)
    }

    pub fn sample(&mut self) -> Sample {
        // SAFETY: 열린 조회다.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return Sample::default();
        }
        Sample {
            engine: read(self.engine),
            dedicated: read(self.dedicated),
            adapter_dedicated: read(self.adapter_dedicated),
            adapter_shared: read(self.adapter_shared),
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: 이 값만 조회를 소유한다.
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn check(code: u32) -> Result<(), String> {
    if code == 0 { Ok(()) } else { Err(format!("성능 카운터 오류 0x{code:08X}")) }
}

fn read(counter: PDH_HCOUNTER) -> Values {
    type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
    let format: PDH_FMT = PDH_FMT_DOUBLE;
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: 버퍼 없이 불러 필요한 바이트 수만 묻는다.
    if unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None) }
        != PDH_MORE_DATA
    {
        return Vec::new();
    }
    // 항목 뒤에 이름 문자열이 이어지므로 바이트 크기에 맞춰 넉넉히 잡는다.
    let mut buffer = vec![Item::default(); size as usize / size_of::<Item>() + 1];
    size = (buffer.len() * size_of::<Item>()) as u32;
    // SAFETY: 버퍼는 size바이트이고, 이름 포인터는 버퍼가 살아 있는 동안만 읽는다.
    unsafe {
        if PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut size,
            &mut count,
            Some(buffer.as_mut_ptr()),
        ) != 0
        {
            return Vec::new();
        }
        buffer[..count as usize]
            .iter()
            // 0은 정상, 1은 새 값이다. 막 생겼거나 사라진 항목은 건너뛴다.
            .filter(|i| i.FmtValue.CStatus <= 1)
            .filter_map(|i| {
                let name = i.szName.to_string().ok()?.to_lowercase();
                Some((name, i.FmtValue.Anonymous.doubleValue))
            })
            .collect()
    }
}
