// SPDX-License-Identifier: Apache-2.0
//! The shape of the Java source `oliviadb codegen --lang java` writes, which teams commit and
//! review (OliviaDB/oliviadb#28-#38): lines short enough to read in a diff, only the imports a file
//! uses, a decoder that reads through accessors (never a cast), the runtime check, no transport
//! detail in a model, a `New` type only where the profile inserts. Whether the code compiles and
//! behaves is tested against a live server in `oliviadb-server/tests/codegen_java.rs`.

use oliviadb_schema::codegen::{Lang, dsl};
use std::collections::BTreeMap;

fn bank() -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec/schema/examples/bank.olv");
    std::fs::read_to_string(p).unwrap()
}

fn generate(profile: Option<&str>) -> BTreeMap<String, String> {
    let sc = oliviadb_schema::load(&bank()).unwrap();
    let opts = dsl::DslOptions { profile: profile.map(String::from), package: Some("gen.bank".into()), ..Default::default() };
    dsl::generate(&sc, Lang::Java, &opts).unwrap().into_iter().collect()
}

fn file<'a>(m: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    m.iter().find(|(k, _)| k.ends_with(&format!("/{name}.java"))).unwrap_or_else(|| panic!("no {name}.java in {:?}", m.keys().collect::<Vec<_>>())).1
}

#[test]
fn lines_are_short_enough_to_review() {
    for profile in [None, Some("teller"), Some("kyc_agent")] {
        for (name, text) in generate(profile) {
            for (i, l) in text.lines().enumerate() {
                assert!(l.len() <= 200, "{name}:{} is {} characters: {}", i + 1, l.len(), &l[..80]);
            }
        }
    }
}

#[test]
fn a_file_imports_what_it_uses_and_nothing_else() {
    for (name, text) in generate(None) {
        assert!(!text.contains(".dsl.*;"), "{name} imports a wildcard");
        for l in text.lines().filter(|l| l.starts_with("import ")) {
            let simple = l.trim_end_matches(';').rsplit('.').next().unwrap();
            let body: String = text.lines().filter(|l| !l.starts_with("import ")).collect::<Vec<_>>().join("\n");
            assert!(body.contains(simple), "{name} imports {simple} and does not use it");
        }
    }
    // The model of a type with children uses the client's classes and not the clients themselves.
    let m = generate(None);
    let c = file(&m, "Customer");
    assert!(!c.contains("import com.oliviadb.client.NativeClient;"));
    assert!(!c.contains("import com.oliviadb.client.OliviaDbClient;"));
}

#[test]
fn decoders_read_through_accessors_and_check_the_runtime() {
    let m = generate(None);
    let a = file(&m, "Account");
    assert!(!a.contains("(Long) m.get") && !a.contains("m.get("), "a cast in the decoder of Account");
    assert!(a.contains("r.str(\"number\")"), "{a}");
    assert!(a.contains("ModelType.requireRuntime("), "no runtime check");
    assert!(!a.contains("boolean isTree)") && !a.contains("boolean isTree,"), "isTree is a component again");
    let c = file(&m, "Customer");
    assert!(c.contains("public boolean isTree()"), "no isTree() method on a model with children");
    assert!(c.contains("r.list(\"accounts\")"));
    assert!(file(&m, "BankDb").contains("RUNTIME_ABI"));
}

// JSpecify describes the output of the decoder, not whether a write can omit that field.
#[test]
fn nullable_components_are_explicit_in_a_null_marked_package() {
    let m = generate(Some("kyc_agent"));
    assert!(file(&m, "package-info").contains("@org.jspecify.annotations.NullMarked"));
    assert!(file(&m, "Customer").contains("@Nullable Path path"));
    assert!(file(&m, "CustomerKind").contains("@Nullable String birthDate"), "masked case field: {}", file(&m, "CustomerKind"));
    let full = generate(None);
    assert!(file(&full, "CustomerKind").contains("Retail(LocalDate birthDate)"));
    assert!(!file(&full, "CustomerKind").contains("@Nullable LocalDate birthDate"));
}

#[test]
fn a_profile_without_inserts_has_no_new_types_and_says_what_it_grants() {
    let m = generate(Some("kyc_agent"));
    for (k, t) in &m {
        if k.ends_with("/Customer.java") {
            assert!(!t.contains("record New("), "Customer.New in a profile that cannot insert");
        }
    }
    assert!(!m.keys().any(|k| k.ends_with("/CustomerKindNew.java")), "a second hierarchy for a profile that cannot insert");
    let p = file(&m, "CustomerPath");
    assert!(p.contains("Profile {@code kyc_agent} grants on this path:"), "{p}");
}

#[test]
fn the_grants_limit_is_the_listings_default() {
    let m = generate(Some("teller"));
    let t = file(&m, "TxnColl");
    assert!(t.contains("public OptionalInt grantLimit()") && t.contains("return OptionalInt.of(100);"), "{t}");
    assert!(t.contains("list (limit 100)"), "{t}");
}

// OliviaDB/oliviadb#28: a type is described with typed descriptors and a builder, not a
// ten-argument constructor and type strings; an enum's stored codes are written in the enum.
#[test]
fn a_type_is_a_builder_with_typed_descriptors() {
    let m = generate(None);
    for (name, text) in &m {
        assert!(!text.contains("new ModelType<>("), "{name} calls the constructor of ModelType");
        assert!(!text.contains("new ModelType.Numbered("), "{name} lists the fields a second time");
        assert!(!text.contains("Map.entry(\"") || !text.contains("F.of("), "{name} still has the F tables");
    }
    let a = file(&m, "Account");
    assert!(a.contains("ModelType.<Account>of("), "{a}");
    assert!(a.contains("FieldType.decimal("), "{a}");
    assert!(a.contains(".build(r -> new Account("), "{a}");
    let status = m.iter().find(|(k, t)| k.ends_with("Status.java") && t.contains("enum")).expect("an enum with codes");
    assert!(status.1.contains("implements Coded") && status.1.contains("public String code()"), "{}", status.1);
}

// OliviaDB/oliviadb#32: a model keeps the path the answer named, and gives the typed path.
#[test]
fn a_model_carries_its_path() {
    let m = generate(None);
    let e = file(&m, "Account");
    assert!(e.contains("Path path)"), "{e}");
    assert!(e.contains("r.path()"), "{e}");
    assert!(e.contains("public AccountPath node()"), "{e}");
}

// OliviaDB/oliviadb#36: a watch is a batch over HTTP and a stream over the native protocol; each
// is a method of one class only.
#[test]
fn watch_is_a_method_of_the_transport_that_has_it() {
    let m = generate(Some("teller"));
    let db = file(&m, "BankDb");
    assert!(!db.contains("watch("), "the plain Db has no watch");
    let has_watch = m.keys().any(|k| k.ends_with("BankHttpDb.java"));
    if has_watch {
        assert!(file(&m, "BankHttpDb").contains("extends HttpDb"));
        assert!(file(&m, "BankNativeDb").contains("extends NativeDb"));
    }
    assert!(db.contains("NativeTransport client"), "the native constructor takes the transport: {db}");
}

// OliviaDB/oliviadb#112: a generated model serialises to JSON through Jackson (2 and 3 share the
// annotations package): an enum as its member name, a variant with its discriminator, and no
// `tree` property from `isTree()`. The code is checked by its text here; the round trip through
// a mapper is a test of the Java client (`GeneratedJsonTest`).
#[test]
fn models_carry_the_jackson_annotations_that_make_their_json_right() {
    for profile in [None, Some("teller")] {
        let m = generate(profile);
        let c = file(&m, "Customer");
        assert!(
            !c.contains("public boolean isTree()") || c.contains("@com.fasterxml.jackson.annotation.JsonIgnore\n    public boolean isTree()"),
            "isTree leaks into JSON:\n{c}"
        );
        if profile.is_none() {
            assert!(c.contains("public boolean isTree()"));
        }
        let variants: Vec<&String> = m.iter().filter(|(_, t)| t.contains("sealed interface") && t.contains("extends Case")).map(|(_, t)| t).collect();
        assert!(!variants.is_empty(), "the bank has a variant");
        for v in variants {
            assert!(v.contains("@com.fasterxml.jackson.annotation.JsonTypeInfo(use = com.fasterxml.jackson.annotation.JsonTypeInfo.Id.NAME"), "{v}");
            assert!(v.contains("property = \"kind\""), "{v}");
            assert!(v.contains("JsonSubTypes.Type(value = "), "{v}");
        }
        let enums: Vec<&String> = m.iter().filter(|(_, t)| t.contains("implements Coded")).map(|(_, t)| t).collect();
        for e in enums {
            assert!(e.contains("@com.fasterxml.jackson.annotation.JsonValue\n    @Override\n    public String wire()"), "{e}");
        }
    }
}

// OliviaDB/oliviadb#135: the generated Db class lists the layout id of every node type, so the
// starter can compare them with the server's catalog (a field type changed under an unchanged version).
#[test]
fn the_db_class_lists_the_layouts() {
    let m = generate(None);
    let db = file(&m, "BankDb");
    assert!(db.contains("Map<String, String> LAYOUTS"), "{db}");
    assert!(db.contains("Map.entry(\"Customer\", \"sha256:"), "{db}");
    assert!(db.contains("Map.entry(\"Customer/Account\", \"sha256:"), "{db}");
}

// OliviaDB/oliviadb#92 items 9 and 13: the javadoc of `X.of(Ref<X>)` does not name another
// schema's types, and a profile with no lookup has no empty `Index` class.
#[test]
fn no_empty_index_class_and_a_javadoc_that_names_no_foreign_type() {
    let m = generate(Some("kyc_agent"));
    assert!(!m.keys().any(|k| k.ends_with("/Index.java")), "kyc_agent has no lookup: {:?}", m.keys().collect::<Vec<_>>());
    let all = generate(None);
    assert!(all.keys().any(|k| k.ends_with("/Index.java")), "a schema with indexes keeps its Index class");
    assert!(all.values().all(|t| !t.contains("account.customer()")), "the javadoc named a type of another schema");
}

// OliviaDB/oliviadb#92 items 8, 10, 11 and 12: a grant limit is an OptionalInt, an index part that
// is a reference takes a `Ref`, a path class checks its path's type, and the children of a model are
// declared `Children<T>`.
#[test]
fn the_api_shape_of_limits_index_refs_paths_and_children() {
    let m = generate(Some("teller"));
    let t = file(&m, "TxnColl");
    assert!(t.contains("public OptionalInt grantLimit()") && t.contains("return OptionalInt.of(100);"), "{t}");
    assert!(t.contains("import java.util.OptionalInt;"), "{t}");
    assert!(!t.contains("Integer grantLimit"), "{t}");

    let all = generate(None);
    let ix = file(&all, "Index");
    assert!(ix.contains("Ref<Merchant> merchant"), "an index on a ref takes a Ref: {ix}");
    assert!(!ix.contains("String merchant"), "{ix}");

    let p = file(&all, "AccountPath");
    assert!(p.contains("public AccountPath {\n        path.requireType(\"Customer/Account\", true);"), "{p}");
    let c = file(&all, "AccountColl");
    assert!(c.contains("public AccountColl {\n        path.requireType(\"Customer/Account\", false);"), "{c}");

    let cu = file(&all, "Customer");
    assert!(cu.contains("Children<Account> accounts"), "{cu}");
    assert!(!cu.contains("List<Account> accounts"), "{cu}");
    assert!(cu.contains("return accounts.isRead();"), "{cu}");
}

// OliviaDB/oliviadb#113: `--spring` emits AggregateRepository interfaces and AggregateMapping
// beans for roots with full CRUD grants, with prefix/range and root-index queries only.
#[test]
fn spring_option_emits_repositories_and_mappings_for_crud_roots() {
    let schema = r#"
schema shop version 1
aggregate Shelf {
  key id: string(16)
  1 label: string(40)
  2 code: string(12)
  child Book [isbn: string(13)] unique { 1 title: string(40) }
}
aggregate Readonly {
  key id: string(16)
  1 name: string(40)
}
index shelves_by_label on Shelf(label)
index shelf_by_code on Shelf(code) unique
index book_by_isbn on Shelf/Book(isbn) unique
profile app for service "app" {
  get    Shelf/{id}/**
  list   Shelf limit 100
  insert Shelf
  update Shelf/{id} fields(label, code)
  delete Shelf/{id}
  lookup shelves_by_label -> Shelf
  lookup shelf_by_code -> Shelf
  lookup book_by_isbn -> Shelf
  get    Readonly/{id}
  list   Readonly limit 50
}
"#;
    let sc = oliviadb_schema::load(schema).unwrap();
    // Without --spring, no repository files are emitted.
    let plain: BTreeMap<String, String> =
        dsl::generate(&sc, Lang::Java, &dsl::DslOptions { profile: Some("app".into()), package: Some("gen.shop".into()), ..Default::default() })
            .unwrap()
            .into_iter()
            .collect();
    assert!(!plain.keys().any(|k| k.ends_with("Repository.java") || k.ends_with("Repositories.java")));

    let spring: BTreeMap<String, String> =
        dsl::generate(&sc, Lang::Java, &dsl::DslOptions { profile: Some("app".into()), package: Some("gen.shop".into()), spring: true, ..Default::default() })
            .unwrap()
            .into_iter()
            .collect();
    // Readonly lacks insert/update/delete, so no repository is generated for it.
    assert!(!spring.keys().any(|k| k.ends_with("/ReadonlyRepository.java")));
    let repo = file(&spring, "ShelfRepository");
    assert!(repo.contains("public interface ShelfRepository extends AggregateRepository<Shelf, String>"), "{repo}");
    assert!(repo.contains("List<Shelf> findByIdStartingWith(String prefix);"), "{repo}");
    assert!(repo.contains("List<Shelf> findByIdBetween(String from, String to);"), "{repo}");
    assert!(repo.contains("List<Shelf> findByLabel(String label);"), "{repo}");
    assert!(repo.contains("Optional<Shelf> findByCode(String code);"), "{repo}");
    // book_by_isbn is on Shelf/Book (not a property of Shelf), so it must not be emitted.
    assert!(!repo.contains("findByIsbn"), "{repo}");

    let cfg = file(&spring, "ShopRepositories");
    assert!(cfg.contains("@Configuration(proxyBeanMethods = false)"), "{cfg}");
    assert!(cfg.contains("AggregateMapping<Shelf, String> shelfMapping()"), "{cfg}");
    assert!(cfg.contains(".withKeyRanges(Comparator.naturalOrder())"), "{cfg}");
    assert!(cfg.contains(".withManyIndex(\"label\", String.class, Index::shelvesByLabel)"), "{cfg}");
    assert!(cfg.contains(".withUniqueIndex(\"code\", String.class, Index::shelfByCode)"), "{cfg}");
    assert!(!cfg.contains("bookByIsbn"), "{cfg}");

    // Every generated file imports only what it uses.
    for (name, text) in &spring {
        for l in text.lines().filter(|l| l.starts_with("import ")) {
            let simple = l.trim_end_matches(';').rsplit('.').next().unwrap();
            let body: String = text.lines().filter(|l| !l.starts_with("import ")).collect::<Vec<_>>().join("\n");
            assert!(body.contains(simple), "{name} imports {simple} and does not use it");
        }
    }
}
