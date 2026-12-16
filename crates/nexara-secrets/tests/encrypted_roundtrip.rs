use nexara_secrets::{AsyncSecretStore, EncryptedFileSecretStore, SecretStore, SecretValue};

#[test]
fn encrypted_store_roundtrips_without_plaintext_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let store =
        EncryptedFileSecretStore::new(dir.path().join("secrets.json"), dir.path().join("key.bin"));
    SecretStore::put(&store, "token", SecretValue::new("super-secret")).unwrap();

    assert_eq!(
        SecretStore::get(&store, "token").unwrap().unwrap().expose(),
        "super-secret"
    );
    let on_disk = std::fs::read_to_string(dir.path().join("secrets.json")).unwrap();
    assert!(!on_disk.contains("super-secret"));
}

#[tokio::test]
async fn encrypted_store_async_wrapper_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let store =
        EncryptedFileSecretStore::new(dir.path().join("secrets.json"), dir.path().join("key.bin"));
    AsyncSecretStore::put(&store, "token", SecretValue::new("super-secret"))
        .await
        .unwrap();

    assert_eq!(
        AsyncSecretStore::get(&store, "token")
            .await
            .unwrap()
            .unwrap()
            .expose(),
        "super-secret"
    );
}

#[test]
fn invalid_nonce_returns_an_error_without_creating_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.json");
    let key = dir.path().join("key.bin");
    std::fs::write(&path, r#"{"nonce_b64":"AA==","ciphertext_b64":""}"#).unwrap();
    let store = EncryptedFileSecretStore::new(path, &key);
    assert!(SecretStore::get(&store, "token").is_err());
    assert!(!key.exists());
}

#[test]
fn concurrent_writers_keep_every_secret_and_share_one_key() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("key");
    let start = std::sync::Barrier::new(16);
    std::thread::scope(|scope| {
        for i in 0..16 {
            let store =
                EncryptedFileSecretStore::new(dir.path().join(format!("vault-{}", i % 2)), &key);
            let start = &start;
            scope.spawn(move || {
                start.wait();
                SecretStore::put(&store, &i.to_string(), SecretValue::new("value")).unwrap();
            });
        }
    });
    for i in 0..16 {
        let store =
            EncryptedFileSecretStore::new(dir.path().join(format!("vault-{}", i % 2)), &key);
        assert_eq!(
            SecretStore::get(&store, &i.to_string())
                .unwrap()
                .unwrap()
                .expose(),
            "value"
        );
    }
}

#[test]
fn missing_key_cannot_replace_existing_encrypted_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault");
    let key = dir.path().join("key");
    let store = EncryptedFileSecretStore::new(&path, &key);
    SecretStore::put(&store, "first", SecretValue::new("value")).unwrap();
    let original = std::fs::read(&path).unwrap();
    std::fs::rename(&key, dir.path().join("saved-key")).unwrap();
    assert!(SecretStore::delete(&store, "first").is_err());
    assert!(!key.exists());
    assert_eq!(std::fs::read(path).unwrap(), original);
}
