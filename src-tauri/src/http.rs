#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
const DISTRUSTED_ROOTS: [&str; 3] = [
    // emSign Root CA - C1 and emSign ECC Root CA - C3, Mozilla bug 2083709.
    "125609aa301da0a249b97a8239cb6a34216f44dcac9f3954b14292f2e8c8608f",
    "bc4d809b15189d78db3e1d8cf4f9726a795da1643ca5f1358e1ddb0edc0d7eb3",
    // emSign ECC Root CA - G3, Mozilla bug 2084101.
    "86a1ecba089c4a8d3bbe2734c612ba341d813e043cf9e8a862cd5c57a36bbe6b",
];

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
fn distrusted_root(der: &[u8]) -> bool {
    use sha2::{Digest, Sha256};

    let fingerprint = format!("{:x}", Sha256::digest(der));
    DISTRUSTED_ROOTS.contains(&fingerprint.as_str())
}

pub fn client_builder() -> reqwest::ClientBuilder {
    with_certificate_policy(reqwest::Client::builder())
}

#[cfg(target_os = "linux")]
pub fn write_git_ca_bundle(output: impl std::io::Write) -> std::io::Result<()> {
    write_pem_bundle(output, rustls_native_certs::load_native_certs().certs)
}

#[cfg(target_os = "linux")]
fn write_pem_bundle(
    mut output: impl std::io::Write,
    roots: impl IntoIterator<Item = impl AsRef<[u8]>>,
) -> std::io::Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};

    for certificate in trusted_roots(roots) {
        writeln!(output, "-----BEGIN CERTIFICATE-----")?;
        let encoded = STANDARD.encode(certificate);
        for line in encoded.as_bytes().chunks(64) {
            output.write_all(line)?;
            output.write_all(b"\n")?;
        }
        writeln!(output, "-----END CERTIFICATE-----")?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn trusted_roots<Root: AsRef<[u8]>>(
    roots: impl IntoIterator<Item = Root>,
) -> impl Iterator<Item = Root> {
    roots
        .into_iter()
        .filter(|certificate| !distrusted_root(certificate.as_ref()))
}

pub fn with_certificate_policy(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    #[cfg(target_os = "linux")]
    {
        // On Linux reqwest's default verifier also loads these system roots
        // through rustls-native-certs. Retain the same source, including custom CAs.
        let roots = trusted_roots(rustls_native_certs::load_native_certs().certs)
            .filter_map(|certificate| reqwest::Certificate::from_der(certificate.as_ref()).ok());
        builder.tls_certs_only(roots)
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        builder.tls_backend_preconfigured(native::tls_config())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        builder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    fn pem_roots(pem: &str) -> impl Iterator<Item = Vec<u8>> + '_ {
        pem.split("-----BEGIN CERTIFICATE-----\n")
            .skip(1)
            .map(|certificate| {
                let (body, _) = certificate.split_once("-----END CERTIFICATE-----").unwrap();
                STANDARD.decode(body.lines().collect::<String>()).unwrap()
            })
    }

    #[test]
    fn rejects_the_three_removed_emsign_roots_without_blocking_the_other_emsign_root() {
        let fixtures = include_str!("http/emsign-test-roots.pem");
        let roots: Vec<_> = pem_roots(fixtures).collect();
        assert_eq!(roots.len(), 4);
        for (root, expected_distrust) in roots.iter().zip([true, true, true, false]) {
            assert!(reqwest::Certificate::from_der(root).is_ok());
            assert_eq!(distrusted_root(root), expected_distrust);
        }
    }

    #[test]
    fn distrusted_roots_policy_loads_the_remaining_system_trust_store() {
        assert!(client_builder().build().is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn git_ca_bundle_preserves_only_the_trusted_emsign_root() {
        let fixtures = include_str!("http/emsign-test-roots.pem");
        let mut bundle = Vec::new();
        write_pem_bundle(&mut bundle, pem_roots(fixtures)).unwrap();
        let pem = std::str::from_utf8(&bundle).unwrap();
        assert!(pem_roots(pem).eq(pem_roots(fixtures).skip(3)));
    }
}
