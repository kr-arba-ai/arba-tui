//! Windows DNS 캐시. 앱들이 이미 물어본 이름을 읽을 뿐, 새 질의를 내보내지 않는다.

use super::util::wide;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::NetworkManagement::Dns::{
    DNS_QUERY_NO_WIRE_QUERY, DNS_QUERY_OPTIONS, DNS_RECORDA, DNS_TYPE,
    DNS_TYPE_A, DNS_TYPE_AAAA, DnsFree, DnsFreeRecordList, DnsQuery_W,
};
use windows::core::PCWSTR;

#[repr(C)]
struct CacheEntry {
    next: *mut CacheEntry,
    name: *mut u16,
    kind: u16,
    len: u16,
    flags: u32,
}

// 문서화되지 않았지만 `ipconfig /displaydns` 가 쓰는 함수다.
#[link(name = "dnsapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn DnsGetCacheDataTable(table: *mut *mut CacheEntry) -> i32;
}

/// 캐시에 있는 (이름, 레코드 종류).
pub fn cached_names() -> Vec<(String, u16)> {
    let mut out = Vec::new();
    unsafe {
        let mut head: *mut CacheEntry = std::ptr::null_mut();
        if DnsGetCacheDataTable(&mut head) == 0 {
            return out;
        }
        let mut p = head;
        while !p.is_null() {
            let entry = p.read();
            if !entry.name.is_null() {
                if let Ok(name) = PCWSTR(entry.name).to_string()
                    && !name.is_empty()
                {
                    out.push((name, entry.kind));
                }
                DnsFree(Some(entry.name.cast()), Default::default());
            }
            DnsFree(Some(p.cast()), Default::default());
            p = entry.next;
        }
    }
    out
}

/// 캐시 안에서만 주소를 찾는다.
pub fn lookup_cached(name: &str) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for kind in [DNS_TYPE_A, DNS_TYPE_AAAA] {
        query(name, kind, DNS_QUERY_NO_WIRE_QUERY, |r| unsafe {
            if r.wType == DNS_TYPE_A.0 {
                out.push(IpAddr::V4(Ipv4Addr::from(u32::from_be(r.Data.A.IpAddress))));
            } else if r.wType == DNS_TYPE_AAAA.0 {
                out.push(Ipv6Addr::from(r.Data.AAAA.Ip6Address.IP6Byte).to_canonical());
            }
        });
    }
    out
}

fn query(name: &str, kind: DNS_TYPE, opts: DNS_QUERY_OPTIONS, mut each: impl FnMut(&DNS_RECORDA)) {
    let name = wide(name);
    unsafe {
        let mut head = std::ptr::null_mut();
        let status = DnsQuery_W(PCWSTR(name.as_ptr()), kind, opts, None, &mut head, None);
        if status.is_ok() {
            let mut p = head;
            while !p.is_null() {
                each(&*p);
                p = (*p).pNext;
            }
        }
        if !head.is_null() {
            DnsFree(Some(head as *const _), DnsFreeRecordList);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_can_be_walked() {
        // 내용은 PC 마다 다르니 터지지 않는지만 본다.
        for (name, _) in cached_names().iter().take(20) {
            lookup_cached(name);
        }
    }
}
