use daylight_core::document::{Document, DocumentError, Edit, Value};

const ORIGINAL: &str = include_str!("fixtures/preserved.md");

fn set(value: &str) -> Edit {
    Edit::Set(Value::String(value.into()))
}

#[test]
fn parsing_and_noop_keep_the_original_source() {
    let document = Document::parse(ORIGINAL).unwrap();
    assert_eq!(document.raw(), ORIGINAL);
    assert_eq!(document.patch(&[], None).unwrap(), document);
    assert_eq!(
        document
            .patch(&[("status", Edit::Keep), ("absent", Edit::Remove)], None)
            .unwrap(),
        document
    );
    assert_eq!(
        document
            .patch(&[("scheduled", set("2026-11-23"))], None)
            .unwrap(),
        document
    );
    assert!(document.body().starts_with("\n# Notes\n"));
}

#[test]
fn updating_a_field_preserves_unknown_yaml_body_and_comments() {
    let document = Document::parse(ORIGINAL).unwrap();
    let updated = document.patch(&[("status", set("float"))], None).unwrap();
    assert_eq!(
        updated.raw(),
        ORIGINAL.replacen("status: open", "status: float", 1)
    );
    assert_eq!(updated.value("extension"), document.value("extension"));
    assert_eq!(updated.value("description"), document.value("description"));
    assert_eq!(updated.body(), document.body());
}

#[test]
fn removing_a_date_removes_its_line_and_preserves_surrounding_comments() {
    let document = Document::parse(ORIGINAL).unwrap();
    let updated = document
        .patch(&[("scheduled", Edit::Remove), ("due", Edit::Remove)], None)
        .unwrap();
    assert_eq!(
        updated.raw(),
        ORIGINAL
            .replace("scheduled: '2026-11-23'\n", "")
            .replace("due:\n", "")
    );
    assert_eq!(updated.value("scheduled"), None);
    assert!(
        updated
            .raw()
            .contains("# Keep this trailing comment too.\n---")
    );
}

#[test]
fn empty_optional_sets_remove_keys_but_zero_and_false_remain() {
    let document = Document::parse("---\na: x\nb: [x]\nc: {x: y}\nd: x\n---\n").unwrap();
    let updated = document
        .patch(
            &[
                ("a", Edit::Set(Value::Null)),
                ("b", Edit::Set(Value::Array(vec![]))),
                ("c", Edit::Set(Value::Hash(Default::default()))),
                ("d", set("")),
                ("zero", Edit::Set(Value::Integer(0))),
                ("false", Edit::Set(Value::Boolean(false))),
            ],
            None,
        )
        .unwrap();
    assert_eq!(updated.fields().len(), 2);
    assert_eq!(updated.value("zero"), Some(&Value::Integer(0)));
    assert_eq!(updated.value("false"), Some(&Value::Boolean(false)));
}

#[test]
fn crlf_bom_and_body_bytes_survive_a_patch() {
    let raw = format!("\u{feff}{}", ORIGINAL.replace('\n', "\r\n"));
    let document = Document::parse(&raw).unwrap();
    let updated = document.patch(&[("status", set("float"))], None).unwrap();
    assert_eq!(
        updated.raw(),
        raw.replacen("status: open", "status: float", 1)
    );
    assert_eq!(updated.body(), document.body());
}

#[test]
fn unicode_markers_are_converted_before_replacing_later_fields() {
    let raw = "---\ntitle: 'Café 🐘'\n'clé': présent\nstatus: open\n---\n留める\n";
    let document = Document::parse(raw).unwrap();
    let updated = document
        .patch(&[("status", set("float")), ("clé", set("modifié"))], None)
        .unwrap();
    assert_eq!(updated.value("clé"), Some(&Value::String("modifié".into())));
    assert_eq!(updated.value("title"), document.value("title"));
    assert_eq!(updated.body(), "留める\n");
}

#[test]
fn quoted_keys_and_values_are_addressed_by_their_meaning() {
    let raw = "---\n'status': 'open'\n\"extension:key\": 'yes'\n---\n";
    let document = Document::parse(raw).unwrap();
    let updated = document.patch(&[("status", set("float"))], None).unwrap();
    assert_eq!(
        updated.value("status"),
        Some(&Value::String("float".into()))
    );
    assert!(updated.raw().contains("\"extension:key\": 'yes'"));
}

#[test]
fn body_replacement_is_exact_including_whitespace_and_delimiters() {
    let document = Document::parse(ORIGINAL).unwrap();
    let body = "  ## replacement\r\n---\r\n\r\n";
    let updated = document.patch(&[], Some(body)).unwrap();
    assert_eq!(updated.body(), body);
    assert_eq!(updated.fields(), document.fields());
    assert_eq!(document.patch(&[], Some("")).unwrap().body(), "");
}

#[test]
fn new_fields_follow_the_callers_order_and_keep_trailing_comments() {
    let document = Document::parse(ORIGINAL).unwrap();
    let updated = document
        .patch(&[("z_last", set("z")), ("a_next", set("a"))], None)
        .unwrap();
    assert!(
        updated
            .raw()
            .contains("# Keep this trailing comment too.\nz_last: z\na_next: a\n---")
    );
    assert_eq!(updated.body(), document.body());
}

#[test]
fn empty_and_comment_only_frontmatter_accept_new_fields() {
    for raw in [
        "---\n---\nbody",
        "---\n# retain\n\n---\nbody",
        "---\r\n---\r\n",
    ] {
        let document = Document::parse(raw).unwrap();
        let updated = document.patch(&[("status", set("open"))], None).unwrap();
        assert_eq!(updated.value("status"), Some(&Value::String("open".into())));
        assert_eq!(updated.body(), document.body());
        if raw.contains("# retain") {
            assert!(updated.raw().contains("# retain"));
        }
    }
}

#[test]
fn bare_keys_and_unknown_nested_data_are_retained_on_read() {
    let document = Document::parse(ORIGINAL).unwrap();
    assert_eq!(document.value("due"), Some(&Value::Null));
    assert!(matches!(document.value("extension"), Some(Value::Hash(_))));
    let updated = document.patch(&[("new", set("field"))], None).unwrap();
    assert!(updated.raw().contains("due:\n")); // unrequested normalization is forbidden
}

#[test]
fn malformed_duplicate_and_non_mapping_frontmatter_is_rejected() {
    for raw in [
        "body",
        "---\nstatus: open",
        "---\na: [\n---\n",
        "---\na: 1\na: 2\n---\n",
        "---\nnested: {a: 1, a: 2}\n---\n",
        "---\n- task\n---\n",
        "---\nnull\n---\n",
    ] {
        assert!(Document::parse(raw).is_err(), "accepted {raw:?}");
    }
    assert_eq!(
        Document::parse("---\n1: task\n---\n"),
        Err(DocumentError::StringKeysRequired)
    );
}

#[test]
fn unsupported_root_layout_can_be_read_but_is_never_regenerated() {
    for raw in [
        "---\n{status: open, extra: retained}\n---\nbody",
        "---\n  status: open\n  extra: retained\n---\nbody",
    ] {
        let document = Document::parse(raw).unwrap();
        assert_eq!(
            document.patch(&[("status", set("float"))], None),
            Err(DocumentError::UnsupportedLayout)
        );
        assert_eq!(document.raw(), raw);
        assert_eq!(
            document.patch(&[], Some("new body")).unwrap().body(),
            "new body"
        );
    }
}

#[test]
fn changing_an_anchor_cannot_change_an_unrequested_alias_field() {
    let raw = "---\nsource: &shared retained\nother: *shared\nstatus: open\n---\nbody";
    let document = Document::parse(raw).unwrap();
    assert!(document.patch(&[("source", set("changed"))], None).is_err());
    assert_eq!(document.raw(), raw);
    let updated = document.patch(&[("status", set("float"))], None).unwrap();
    assert_eq!(updated.value("other"), document.value("other"));
    assert!(
        updated
            .raw()
            .contains("source: &shared retained\nother: *shared")
    );
}

#[test]
fn duplicate_patch_keys_and_invalid_values_fail_before_returning_an_edit() {
    let document = Document::parse(ORIGINAL).unwrap();
    assert_eq!(
        document.patch(&[("status", Edit::Keep), ("status", set("float"))], None),
        Err(DocumentError::DuplicateEdit("status".into()))
    );
    assert_eq!(
        document.patch(&[("status", Edit::Set(Value::BadValue))], None),
        Err(DocumentError::InvalidValue)
    );
    assert_eq!(document.raw(), ORIGINAL);
}

#[test]
fn removing_the_last_field_retains_the_document_and_body() {
    let raw = "---\nstatus: open\n# keep\n---\nbody\n";
    let updated = Document::parse(raw)
        .unwrap()
        .patch(&[("status", Edit::Remove)], None)
        .unwrap();
    assert_eq!(updated.raw(), "---\n# keep\n---\nbody\n");
    assert!(updated.fields().is_empty());
}

#[test]
fn text_that_looks_like_a_boolean_date_or_clock_stays_text() {
    let document = Document::parse("---\nstatus: open\n---\n").unwrap();
    let updated = document
        .patch(
            &[
                ("boolean_text", set("true")),
                ("date_text", set("2026-11-23")),
                ("clock_text", set("12:30")),
            ],
            None,
        )
        .unwrap();
    for (key, text) in [
        ("boolean_text", "true"),
        ("date_text", "2026-11-23"),
        ("clock_text", "12:30"),
    ] {
        assert_eq!(updated.value(key), Some(&Value::String(text.into())));
    }
}
