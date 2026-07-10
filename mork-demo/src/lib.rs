use hyperon_space::DynSpace;
use metta_on_mork::MorkSpace;

/// The MORK-backed space for the demo examples. MorkSpace is Send + Sync on
/// the send-sync-atoms base, so it goes into DynSpace directly; wrapping it in
/// an extra Mutex self-deadlocks the moment evaluation re-enters the space
/// mid-query (every method took the lock).
pub fn mork_space() -> DynSpace {
    DynSpace::new(MorkSpace::new())
}
