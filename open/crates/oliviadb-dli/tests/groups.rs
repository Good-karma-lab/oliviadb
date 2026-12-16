// SPDX-License-Identifier: Apache-2.0
//! Data set groups: segment types stored in groups of their own give the same answers to
//! every call as the clustered layout.
//!
//! The DATASET statement and the groups it defines: IMS System Utilities, SC19-3662-04,
//! "DATASET statements" (PDF p.50-52): the first DATASET statement defines the primary data set
//! group, each later one a secondary group (HDAM and HIDAM: at most 10), the SEGM statements
//! after a DATASET statement are in its group, and a label shared by DATASET statements puts the
//! segments after them in the group of the first one. A group is a storage choice only:
//! the hierarchic sequence, the positions and the statuses of Application Programming APIs,
//! SC19-3647-04, are those of the database, so every expectation here is the sequence the
//! loaded data gives by that rule, the same with groups and without.

use oliviadb_core::Options;
use oliviadb_core::sim::SimVfs;
use oliviadb_dli::dbd::Dbd;
use oliviadb_dli::{PcbRef, Program, Runtime, Status, System};

const CLUSTERED: &str = "         DBD   NAME=GDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=CUST,PARENT=0,BYTES=4
         FIELD NAME=(CK,SEQ,U),BYTES=2,START=1
         SEGM  NAME=ACCT,PARENT=CUST,BYTES=8
         FIELD NAME=(AK,SEQ,U),BYTES=2,START=1
         SEGM  NAME=TXN,PARENT=ACCT,BYTES=4
         FIELD NAME=(TK,SEQ,U),BYTES=2,START=1
";
const GROUPED: &str = "         DBD   NAME=GDB,ACCESS=(HIDAM,VSAM)
         DATASET DD1=PRIM
         SEGM  NAME=CUST,PARENT=0,BYTES=4
         FIELD NAME=(CK,SEQ,U),BYTES=2,START=1
         DATASET DD1=ACCTS
         SEGM  NAME=ACCT,PARENT=CUST,BYTES=8
         FIELD NAME=(AK,SEQ,U),BYTES=2,START=1
         DATASET DD1=TXNS
         SEGM  NAME=TXN,PARENT=ACCT,BYTES=4
         FIELD NAME=(TK,SEQ,U),BYTES=2,START=1
";
const PSB: &str = "         PCB   TYPE=DB,DBDNAME=GDB,PROCOPT=A,KEYLEN=6
         SENSEG NAME=CUST,PARENT=0
         SENSEG NAME=ACCT,PARENT=CUST
         SENSEG NAME=TXN,PARENT=ACCT
         PSBGEN LANG=COBOL,PSBNAME=GPSB,CMPAT=YES
";
const RT: Runtime = Runtime::ASCII_BE;

struct Prog {
    p: Program,
    mask: Vec<u8>,
}

impl Prog {
    fn new(sys: &mut System) -> Prog {
        let p = sys.schedule("GPSB", RT).unwrap();
        let mut mask = vec![0u8; p.mask_len(PcbRef::Db(0))];
        p.init_mask(PcbRef::Db(0), &mut mask);
        Prog { p, mask }
    }
    fn call(&mut self, sys: &mut System, func: &[u8; 4], io: &mut [u8], ssas: &[&[u8]]) -> Status {
        self.p.call(sys, func, PcbRef::Db(0), &mut self.mask, io, ssas)
    }
}

fn cust(c: u8) -> Vec<u8> {
    format!("CUST    (CK      = 0{c})").into_bytes()
}
fn acct(a: u8) -> Vec<u8> {
    format!("ACCT    (AK      = A{a})").into_bytes()
}

/// Customers 1 and 2, each with accounts A1 and A2, each with transactions T1 and T2.
fn load(sys: &mut System) {
    let mut p = Prog::new(sys);
    for c in 1..=2u8 {
        let mut io = format!("0{c}  ").into_bytes();
        assert_eq!(p.call(sys, b"ISRT", &mut io, &[b"CUST    "]), Status::OK);
        for a in 1..=2u8 {
            let mut io = format!("A{a}      ").into_bytes();
            assert_eq!(p.call(sys, b"ISRT", &mut io, &[&cust(c), b"ACCT    "]), Status::OK);
            for t in 1..=2u8 {
                let mut io = format!("T{t}{c}{a}").into_bytes();
                assert_eq!(p.call(sys, b"ISRT", &mut io, &[&cust(c), &acct(a), b"TXN     "]), Status::OK);
            }
        }
    }
    p.p.sync_point(sys).unwrap();
}

fn open(v: &std::sync::Arc<SimVfs>, dbd: &str) -> System {
    let mut sys = System::open(v.clone(), "g", Options::tiny()).unwrap();
    sys.define_dbd(dbd).unwrap();
    sys.define_psb(PSB).unwrap();
    sys
}

fn walk(sys: &mut System, p: &mut Prog, ssas: &[&[u8]]) -> Vec<String> {
    let mut out = vec![];
    loop {
        let mut io = vec![b' '; 16];
        match p.call(sys, b"GN  ", &mut io, ssas) {
            // OK, or GA / GK: a segment is returned and the status says it is at a higher level or
            // of another type than the one before (Application Programming APIs, "GA", "GK").
            Status::OK | Status::GA | Status::GK => out.push(String::from_utf8_lossy(&io[..4]).trim_end().to_string()),
            s => {
                assert_eq!(s, Status::GB, "a walk ends with GB");
                return out;
            }
        }
        assert!(out.len() < 100);
    }
}

/// The whole database in hierarchic sequence (top to bottom, left to right, Application
/// Programming APIs, "GN/GHN call"): a customer, then each account with its transactions.
fn hierarchic() -> Vec<String> {
    let mut v = vec![];
    for c in 1..=2 {
        v.push(format!("0{c}"));
        for a in 1..=2 {
            v.push(format!("A{a}"));
            for t in 1..=2 {
                v.push(format!("T{t}{c}{a}"));
            }
        }
    }
    v
}

fn layouts() -> [(&'static str, &'static str); 2] {
    [("clustered", CLUSTERED), ("groups", GROUPED)]
}

#[test]
fn the_dataset_statement_defines_groups_by_the_manuals_rules() {
    let d = Dbd::parse(GROUPED).unwrap();
    assert_eq!(d.groups, ["PRIM", "ACCTS", "TXNS"]);
    assert_eq!(d.segments.iter().map(|s| s.group).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(Dbd::parse(CLUSTERED).unwrap().groups.is_empty());
    // A label shared by DATASET statements: the segments after them join the first one's group
    // (the manual's table 3: SEGMENTA and SEGMENTC in the first group, SEGMENTB and SEGMENTD
    // in the second).
    let t3 = "         DBD   NAME=HDBASE,ACCESS=(HDAM,OSAM),RMNAME=(RAND,1,5,8)
DSG1     DATASET DD1=PRIMARY,BLOCK=1648
         SEGM  NAME=SEGMENTA,BYTES=100
         FIELD NAME=(AK,SEQ,U),BYTES=2,START=1
DSG2     DATASET DD1=SECOND,BLOCK=3625
         SEGM  NAME=SEGMENTB,BYTES=50,PARENT=SEGMENTA
DSG1     DATASET
         SEGM  NAME=SEGMENTC,BYTES=100,PARENT=SEGMENTA
DSG2     DATASET
         SEGM  NAME=SEGMENTD,BYTES=50,PARENT=SEGMENTC
";
    let d = Dbd::parse(t3).unwrap();
    assert_eq!(d.segments.iter().map(|s| s.group).collect::<Vec<_>>(), [0, 1, 0, 1]);
    // Refused: a repeated label with operands; an unlabelled DATASET without operands; a
    // second group in a HISAM database; more than ten groups.
    let bad = |body: &str| Dbd::parse(&format!("         DBD   NAME=B,ACCESS=(HIDAM,VSAM)\n{body}")).unwrap_err().msg;
    assert!(bad("L1       DATASET DD1=A\nL1       DATASET DD1=B\n").contains("label"));
    assert!(bad("         DATASET DD1=A\n         DATASET\n").contains("without operands"));
    let hisam = "         DBD   NAME=B,ACCESS=(HISAM,VSAM)\n         DATASET DD1=A\n         DATASET DD1=B\n";
    assert!(Dbd::parse(hisam).unwrap_err().msg.contains("HDAM and HIDAM"));
    let many: String = (0..11).map(|i| format!("         DATASET DD1=D{i}\n")).collect();
    assert!(bad(&many).contains("at most 10"));
}

#[test]
fn a_walk_over_everything_is_the_hierarchic_sequence_with_and_without_groups() {
    for (name, dbd) in layouts() {
        let v = SimVfs::new(21);
        let mut sys = open(&v, dbd);
        load(&mut sys);
        let mut r = Prog::new(&mut sys);
        assert_eq!(walk(&mut sys, &mut r, &[]), hierarchic(), "{name}");
    }
}

#[test]
fn a_walk_over_one_segment_type_and_the_calls_below_a_parent_agree_across_layouts() {
    for (name, dbd) in layouts() {
        let v = SimVfs::new(22);
        let mut sys = open(&v, dbd);
        load(&mut sys);
        let mut r = Prog::new(&mut sys);
        // GN of the account type: A1 and A2 of customer 1, then those of customer 2, then GB.
        assert_eq!(walk(&mut sys, &mut r, &[b"ACCT    "]), ["A1", "A2", "A1", "A2"], "{name}");
        // GNP under customer 2 returns its dependents in hierarchic sequence, then GE.
        let mut p = Prog::new(&mut sys);
        let mut io = vec![b' '; 16];
        assert_eq!(p.call(&mut sys, b"GU  ", &mut io, &[&cust(2)]), Status::OK, "{name}");
        let mut got = vec![];
        loop {
            let mut io = vec![b' '; 16];
            match p.call(&mut sys, b"GNP ", &mut io, &[]) {
                Status::OK | Status::GA | Status::GK => got.push(String::from_utf8_lossy(&io[..4]).trim_end().to_string()),
                s => {
                    assert_eq!(s, Status::GE, "{name}");
                    break;
                }
            }
        }
        assert_eq!(got, ["A1", "T121", "T221", "A2", "T122", "T222"], "{name}");
        // A qualified GU into the third level.
        let mut io = vec![b' '; 16];
        assert_eq!(p.call(&mut sys, b"GU  ", &mut io, &[&cust(1), &acct(2), b"TXN     (TK      = T2)"]), Status::OK, "{name}");
        assert_eq!(&io[..4], b"T212", "{name}");
        // A key that is not there: GE.
        assert_eq!(p.call(&mut sys, b"GU  ", &mut io, &[&cust(1), &acct(2), b"TXN     (TK      = T9)"]), Status::GE, "{name}");
    }
}

#[test]
fn replace_delete_and_insert_cross_groups_with_cascades() {
    for (name, dbd) in layouts() {
        let v = SimVfs::new(23);
        let mut sys = open(&v, dbd);
        load(&mut sys);
        let mut p = Prog::new(&mut sys);
        // REPL of an account (second group): the data changes, the key stays.
        let mut io = vec![b' '; 16];
        assert_eq!(p.call(&mut sys, b"GHU ", &mut io, &[&cust(1), &acct(1)]), Status::OK, "{name}");
        io[2..8].copy_from_slice(b"BAL=42");
        assert_eq!(p.call(&mut sys, b"REPL", &mut io, &[]), Status::OK, "{name}");
        let mut out = vec![b' '; 16];
        assert_eq!(p.call(&mut sys, b"GU  ", &mut out, &[&cust(1), &acct(1)]), Status::OK, "{name}");
        assert_eq!(&out[..8], b"A1BAL=42", "{name}");
        // DLET of account A2 of customer 1 deletes its transactions in the third group.
        assert_eq!(p.call(&mut sys, b"GHU ", &mut io, &[&cust(1), &acct(2)]), Status::OK, "{name}");
        assert_eq!(p.call(&mut sys, b"DLET", &mut io, &[]), Status::OK, "{name}");
        p.p.sync_point(&mut sys).unwrap();
        let mut r = Prog::new(&mut sys);
        // Customer 1 keeps A1 (changed) with T111 and T211; customer 2 is untouched.
        let got = walk(&mut sys, &mut r, &[]);
        assert_eq!(got, ["01", "A1BA", "T111", "T211", "02", "A1", "T121", "T221", "A2", "T122", "T222"], "{name}");
        // Insert a new account of customer 1 between nothing and the end: it follows A1.
        let mut io = b"A3      ".to_vec();
        assert_eq!(p.call(&mut sys, b"ISRT", &mut io, &[&cust(1), b"ACCT    "]), Status::OK, "{name}");
        let mut io = b"T1X3".to_vec();
        assert_eq!(p.call(&mut sys, b"ISRT", &mut io, &[&cust(1), &acct(3), b"TXN     "]), Status::OK, "{name}");
        p.p.sync_point(&mut sys).unwrap();
        let mut r = Prog::new(&mut sys);
        let got = walk(&mut sys, &mut r, &[]);
        assert_eq!(got[..6], ["01", "A1BA", "T111", "T211", "A3", "T1X3"].map(String::from), "{name}");
    }
}

#[test]
fn a_commit_across_groups_is_all_or_nothing_after_a_crash() {
    for cut in 0..40u64 {
        let v = SimVfs::new(30 + cut);
        {
            let mut sys = open(&v, GROUPED);
            let mut p = Prog::new(&mut sys);
            v.power_off_after(Some(cut * 3 + 1));
            // One unit of work: a customer, an account and a transaction, three groups.
            let mut ok = true;
            let mut io = b"01  ".to_vec();
            ok &= p.call(&mut sys, b"ISRT", &mut io, &[b"CUST    "]) == Status::OK;
            let mut io = b"A1      ".to_vec();
            ok &= p.call(&mut sys, b"ISRT", &mut io, &[&cust(1), b"ACCT    "]) == Status::OK;
            let mut io = b"T111".to_vec();
            ok &= p.call(&mut sys, b"ISRT", &mut io, &[&cust(1), &acct(1), b"TXN     "]) == Status::OK;
            if ok {
                let _ = p.p.sync_point(&mut sys);
            }
        }
        v.crash();
        let mut sys = open(&v, GROUPED);
        let mut r = Prog::new(&mut sys);
        let got = walk(&mut sys, &mut r, &[]);
        assert!(got.is_empty() || got == ["01", "A1", "T111"], "cut {cut}: a partial unit of work survived: {got:?}");
    }
}

#[test]
fn a_database_holding_data_cannot_change_its_groups_silently() {
    if std::env::var("OLIVIADB_DLI_FORCE_GROUPS").is_ok() {
        return; // the switch groups the "clustered" definition too
    }
    let v = SimVfs::new(24);
    {
        let mut sys = open(&v, CLUSTERED);
        load(&mut sys);
    }
    v.crash();
    let mut sys = System::open(v.clone(), "g", Options::tiny()).unwrap();
    sys.define_dbd(GROUPED).unwrap();
    sys.define_psb(PSB).unwrap();
    let msg = sys.schedule("GPSB", RT).err().expect("the changed layout is refused").to_string();
    assert!(msg.contains("regroup"), "refused loudly, got: {msg}");
}

#[test]
fn a_sorted_bulk_load_writes_each_group_and_reads_as_the_clustered_load() {
    use oliviadb_dli::unload::{LoadOptions, MAGIC};
    fn rec(out: &mut Vec<u8>, level: u8, name: &str, data: &[u8]) {
        out.extend_from_slice(&[level, name.len() as u8]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
    }
    let mut u = MAGIC.to_vec();
    u.extend_from_slice(&3u16.to_be_bytes());
    u.extend_from_slice(b"GDB");
    for c in 1..=3u8 {
        rec(&mut u, 1, "CUST", format!("0{c}  ").as_bytes());
        for a in 1..=3u8 {
            rec(&mut u, 2, "ACCT", format!("A{a}      ").as_bytes());
            for t in 1..=3u8 {
                rec(&mut u, 3, "TXN", format!("T{t}{c}{a}").as_bytes());
            }
        }
    }
    u.push(0);
    let run = |dbd: &str, sorted: bool, tag: u64| {
        let v = SimVfs::new(tag);
        let mut sys = open(&v, dbd);
        let opts = LoadOptions { chunk: 4, sorted: Some(sorted) };
        let (n, _) = sys.import_database_with("GDB", &mut u.as_slice(), RT, &opts).unwrap();
        assert_eq!(n, 39);
        let mut p = Prog::new(&mut sys);
        let all = walk(&mut sys, &mut p, &[]);
        let mut p = Prog::new(&mut sys);
        let txns = walk(&mut sys, &mut p, &[b"TXN     "]);
        (all, txns)
    };
    let want = run(CLUSTERED, false, 30);
    assert_eq!(want.0.len(), 39);
    assert_eq!(run(GROUPED, true, 31), want, "sorted load into groups");
    assert_eq!(run(GROUPED, false, 32), want, "unsorted load into groups");
}

/// A second REPL of the segment a get hold call returned replaces it again (Application
/// Programming APIs, SC19-3647-04, "REPL call": the segment stays held after a REPL, and a REPL
/// writes the I/O area's data). The replace that puts back the data the hold read changes what the
/// first replace wrote, so it must be written: the old data the second REPL compares with is
/// the first REPL's, not the hold's read. Also across a group boundary and a sync point.
#[test]
fn a_second_replace_of_a_held_segment_puts_back_the_data_the_hold_read() {
    for (name, dbd) in layouts() {
        let v = SimVfs::new(29);
        let mut sys = open(&v, dbd);
        load(&mut sys);
        let mut p = Prog::new(&mut sys);
        let mut io = vec![b' '; 16];
        assert_eq!(p.call(&mut sys, b"GHU ", &mut io, &[&cust(1), &acct(1)]), Status::OK, "{name}");
        let read = io[..8].to_vec();
        io[2..8].copy_from_slice(b"BAL=42");
        assert_eq!(p.call(&mut sys, b"REPL", &mut io, &[]), Status::OK, "{name}");
        io[..8].copy_from_slice(&read);
        assert_eq!(p.call(&mut sys, b"REPL", &mut io, &[]), Status::OK, "{name}");
        let mut out = vec![b' '; 16];
        assert_eq!(p.call(&mut sys, b"GU  ", &mut out, &[&cust(1), &acct(1)]), Status::OK, "{name}");
        assert_eq!(&out[..8], &read[..], "{name}: the second REPL's data");
        // After a sync point the hold is over; a new hold reads the committed data.
        p.p.sync_point(&mut sys).unwrap();
        assert_eq!(p.call(&mut sys, b"GHU ", &mut io, &[&cust(1), &acct(1)]), Status::OK, "{name}");
        io[2..8].copy_from_slice(b"BAL=77");
        assert_eq!(p.call(&mut sys, b"REPL", &mut io, &[]), Status::OK, "{name}");
        p.p.sync_point(&mut sys).unwrap();
        let mut r = Prog::new(&mut sys);
        assert_eq!(r.call(&mut sys, b"GU  ", &mut out, &[&cust(1), &acct(1)]), Status::OK, "{name}");
        assert_eq!(&out[..8], b"A1BAL=77", "{name}");
    }
}

/// OliviaDB/oliviadb#288: an imported DBD's data set groups are in the schema it gives (`group`
/// on a type whose group differs from its parent's, spec/schema.md 4.10), in the text and in the
/// JSON, and read back they are the DBD's groups. The groups are those of the manual's table 3
/// (SC19-3662-04, "DATASET statements"): SEGMENTA and SEGMENTC in the first group, SEGMENTB and
/// SEGMENTD in the second.
#[test]
fn an_imported_dbd_exports_its_data_set_groups() {
    let t3 = "         DBD   NAME=HDBASE,ACCESS=(HDAM,OSAM),RMNAME=(RAND,1,5,8)
DSG1     DATASET DD1=PRIMARY,BLOCK=1648
         SEGM  NAME=SEGMENTA,BYTES=100
         FIELD NAME=(AK,SEQ,U),BYTES=2,START=1
DSG2     DATASET DD1=SECOND,BLOCK=3625
         SEGM  NAME=SEGMENTB,BYTES=50,PARENT=SEGMENTA
DSG1     DATASET
         SEGM  NAME=SEGMENTC,BYTES=100,PARENT=SEGMENTA
DSG2     DATASET
         SEGM  NAME=SEGMENTD,BYTES=50,PARENT=SEGMENTC
";
    let d = std::sync::Arc::new(Dbd::parse(t3).unwrap());
    let sc = oliviadb_dli::ir::library("t", 1, std::slice::from_ref(&d), &[]);
    let text = oliviadb_schema::fmt::format(&sc);
    let json = oliviadb_schema::canon::canonical(&sc);
    assert_eq!(text.matches("group SECOND").count(), 2, "B and D: {text}");
    assert_eq!(text.matches("group ").count(), 2, "C is in its parent's group, A is the root: {text}");
    assert!(json.contains("\"group\":\"SECOND\""), "{json}");
    // Read back: the same group of every segment.
    let back = oliviadb_schema::load(&text).unwrap();
    let a = back.aggregate("HDBASE").unwrap();
    let d2 = oliviadb_dli::ir::to_dbd(a, &[]).unwrap();
    assert_eq!(d2.segments.iter().map(|s| s.group).collect::<Vec<_>>(), [0, 1, 0, 1]);
    // `primary` where a child goes back to the clustered group below a grouped parent.
    let d3 = std::sync::Arc::new(
        Dbd::parse(
            "         DBD   NAME=PB,ACCESS=(HIDAM,VSAM)
         DATASET DD1=P
         SEGM  NAME=R,BYTES=4
         FIELD NAME=(RK,SEQ,U),BYTES=2,START=1
DS2      DATASET DD1=Q
         SEGM  NAME=S,PARENT=R,BYTES=4
         DATASET DD1=P
         SEGM  NAME=T,PARENT=S,BYTES=4
",
        )
        .unwrap(),
    );
    // (a second DATASET with the first's DD1 is a new group of the same name; only that T's
    // group differs from S's matters)
    assert_ne!(d3.segments[1].group, d3.segments[2].group);
    let t = oliviadb_schema::fmt::format(&oliviadb_dli::ir::library("t", 1, &[d3], &[]));
    assert!(t.contains("group Q") && t.matches("group ").count() == 2, "{t}");
}
