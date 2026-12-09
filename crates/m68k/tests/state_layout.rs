//! Save states hold these structs (as bincode, field by field): a field added, renamed or moved makes old states unreadable.

#[test]
fn the_68020_cpu_serializes_as_before() {
    assert_eq!(
        serde_json::to_string(&m68k::Cpu::new(m68k::Model::M68020)).unwrap(),
        r#"{"d":[0,0,0,0,0,0,0,0],"a":[0,0,0,0,0,0,0,0],"pc":0,"sr":9984,"model":"M68020","timing":false,"icache":{"tags":[[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]],"valid":0,"held":null,"tail":0},"address_mask":4294967295,"usp":0,"isp":0,"msp":0,"vbr":0,"sfc":0,"dfc":0,"cacr":0,"caar":0,"regs040":{"tc":0,"itt0":0,"itt1":0,"dtt0":0,"dtt1":0,"mmusr":0,"urp":0,"srp":0},"ipl":0,"nmi_seen":false,"stopped":false,"halted":false}"#
    );
}

#[test]
fn the_68000_cpu_serializes_as_before() {
    assert_eq!(
        serde_json::to_string(&m68k::m68000::Cpu::new()).unwrap(),
        r#"{"d":[0,0,0,0,0,0,0,0],"a":[0,0,0,0,0,0,0],"usp":0,"ssp":0,"pc":0,"sr":9984,"prefetch":[0,0],"run":"Running","ipl":0,"nmi_seen":false}"#
    );
}
