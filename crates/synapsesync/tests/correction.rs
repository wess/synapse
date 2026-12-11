use synapsesync::correction::{Correction, Operation, open};
use synapsesync::{Key, Record, Scope, opid, seal};

#[test]
fn correction_identity_is_pinned_and_legacy_memories_still_open() {
    let key = Key::new([17; 32]);
    let correction = Correction {
        source: "a".repeat(64),
        replacement: Some("b".repeat(64)),
        revision: 1,
    };
    let id = correction.id();
    assert_eq!(
        id,
        "47bfa2c82dd64a5db1ce361295c7ca5df71a18b198390a0b74b71b25c806d051"
    );
    let envelope = correction.seal(&key).unwrap();
    assert!(envelope.len() < 256);
    assert!(synapsesync::open(&key, &id, &envelope).is_err());
    assert!(open(&Key::new([18; 32]), &id, &envelope).is_err());
    assert!(
        matches!(open(&key, &id, &envelope).unwrap(), Operation::Correction(record) if record == correction)
    );

    let old = Record::Put {
        body: "Always sign release tags.".into(),
        source: "".into(),
        scope: Scope::Global,
        project: "".into(),
        created: 1,
    };
    let id = opid(&old);
    let envelope = seal(&key, &id, &old).unwrap();
    assert!(
        matches!(open(&key, &id, &envelope).unwrap(), Operation::Memory(record) if record == old)
    );
}

#[test]
fn invalid_and_self_replacement_are_refused() {
    let key = Key::new([17; 32]);
    let mut correction = Correction {
        source: "a".repeat(64),
        replacement: Some("a".repeat(64)),
        revision: 1,
    };
    assert!(correction.seal(&key).is_err());
    correction.replacement = None;
    correction.revision = 0;
    assert!(correction.seal(&key).is_err());
    correction.revision = 1;
    correction.source = "/local/checkout".into();
    assert!(correction.seal(&key).is_err());
}
