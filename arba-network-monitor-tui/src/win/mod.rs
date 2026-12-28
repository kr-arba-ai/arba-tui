//! Windows 가 이미 알고 있는 네트워크 정보를 읽는다. `icmp` 만 실제로 패킷을 내보낸다.
//! arba-network-monitor 의 probe 크레이트에서 필요한 부분만 옮겨 왔다.

pub mod dns;
pub mod etw;
pub mod icmp;
pub mod iface;
pub mod procs;
pub mod region;
pub mod sockets;
mod util;

pub use util::is_elevated;
