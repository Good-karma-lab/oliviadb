// SPDX-License-Identifier: Apache-2.0
//! Optional fields in the generated Rust code (`spec/sdk-dsl.md` 2): `Option<T>` in the model and
//! in the new-node type, `set_x` and `clear_x` in the patch, over HTTP and over the native
//! protocol (rows with presence bits). Expected values are worked out by hand from the writes.
use people::*;

fn run(db: &Db, id: &str) {
    // An insert leaves the optional fields it does not give absent.
    db.insert(Person::all(), NewPerson { id: id.into(), name: "Ann".into(), phone: Some("555".into()), note: None, age: None, tier: None }).send().unwrap();
    let p: Person = db.get(Person::key(id)).send().unwrap();
    assert_eq!((p.phone.as_deref(), p.note.clone(), p.age, p.tier), (Some("555"), None, None, None));
    // set: a value; an empty string and a zero are values, not absent.
    db.update(Person::key(id), PersonPatch::new().set_note("".into()).set_age(0)).unwrap();
    let p = db.get(Person::key(id)).send().unwrap();
    assert_eq!((p.note.as_deref(), p.age, p.phone.as_deref()), (Some(""), Some(0), Some("555")));
    // clear: absent again; the fields the patch does not name keep their values.
    db.update(Person::key(id), PersonPatch::new().clear_note().clear_age().set_tier(PersonTier::Gold)).unwrap();
    let p = db.get(Person::key(id)).send().unwrap();
    assert_eq!((p.note.clone(), p.age, p.phone.as_deref(), p.tier), (None, None, Some("555"), Some(PersonTier::Gold)));
    db.update(Person::key(id), PersonPatch::new().clear_phone().clear_tier()).unwrap();
    let p = db.get(Person::key(id)).send().unwrap();
    assert_eq!((p.phone, p.tier, p.name.as_str()), (None, None, "Ann"));
}

fn main() {
    let url = std::env::var("OLIVIADB_URL").unwrap();
    let native = std::env::var("OLIVIADB_NATIVE_ADDR").unwrap();
    let key = std::env::var("OLIVIADB_KEY").unwrap();
    let http = Db::new(oliviadb::Client::builder([url.as_str()]).api_key(&key).build().unwrap());
    let rows = Db::new(oliviadb::native::Native::connect_tcp(&native, "token", &key).unwrap());
    run(&http, "H1");
    run(&rows, "N1");
    // Both transports read the same nodes alike.
    assert_eq!(http.get(Person::key("N1")).send().unwrap(), rows.get(Person::key("N1")).send().unwrap());
    println!("dsl optional: all tasks passed over HTTP and the native protocol");
}
