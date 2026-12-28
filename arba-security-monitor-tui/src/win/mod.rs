//! Windows 가 이미 알고 있는 정보를 읽기만 한다. 설정을 바꾸거나 패킷을 내보내지 않는다.
//! dns, procs, region, sockets, util 은 arba-network-monitor-tui 에서 옮겨 왔다.

pub mod dns;
pub mod procs;
pub mod region;
pub mod registry;
pub mod sign;
pub mod sockets;
pub mod tasks;
mod util;

pub use util::{expand, is_elevated};
