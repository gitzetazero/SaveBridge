use savebridge_link::Fingerprint;
use savebridge_sync::{Decision, Side, decide};

const A: Option<Fingerprint> = Some(Fingerprint([1; 32]));
const B: Option<Fingerprint> = Some(Fingerprint([2; 32]));
const C: Option<Fingerprint> = Some(Fingerprint([3; 32]));

#[test]
fn decision_table() {
    let to_switch = Decision::Copy { from: Side::Pc };
    let to_pc = Decision::Copy { from: Side::Switch };
    for shared in [None, A, B] {
        assert_eq!(decide(None, None, shared), Decision::Nothing);
        assert_eq!(decide(A, None, shared), to_switch, "{shared:?}");
        assert_eq!(decide(None, A, shared), to_pc, "{shared:?}");
        assert_eq!(decide(A, A, shared), Decision::InSync, "{shared:?}");
    }
    assert_eq!(decide(B, A, A), to_switch);
    assert_eq!(decide(A, B, A), to_pc);
    assert_eq!(decide(B, C, A), Decision::Ask);
    assert_eq!(decide(A, B, None), Decision::Ask);
}
