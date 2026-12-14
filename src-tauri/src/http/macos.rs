use core_foundation::date::CFDate;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, Error, OtherError};
use security_framework::{
    certificate::SecCertificate, policy::SecPolicy, secure_transport::SslProtocolSide,
    trust::SecTrust,
};

pub(super) fn verify_chain(
    leaf: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    server: &ServerName<'_>,
    ocsp: &[u8],
    now: UnixTime,
) -> Result<(), Error> {
    let certificates = std::iter::once(leaf)
        .chain(intermediates)
        .map(|certificate| {
            SecCertificate::from_der(certificate.as_ref())
                .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let server = server.to_str();
    let policy = SecPolicy::create_ssl(SslProtocolSide::SERVER, Some(&server));
    let mut trust = SecTrust::create_with_certificates(&certificates, &[policy])
        .map_err(|error| Error::Other(OtherError(Arc::new(error))))?;
    // Core Foundation counts seconds from 2001-01-01, rather than the Unix epoch.
    let verify_date = CFDate::new(now.as_secs() as f64 - 978_307_200.0);
    trust
        .set_trust_verify_date(&verify_date)
        .map_err(|error| Error::Other(OtherError(Arc::new(error))))?;
    if !ocsp.is_empty() {
        trust
            .set_trust_ocsp_response(std::iter::once(ocsp))
            .map_err(|error| Error::Other(OtherError(Arc::new(error))))?;
    }
    trust.evaluate_with_error().map_err(|error| {
        Error::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(
            std::io::Error::other(error.to_string()),
        ))))
    })?;
    let chain = trust.chain();
    if chain.is_empty()
        || chain
            .iter()
            .any(|certificate| super::distrusted_root(&certificate.to_der()))
    {
        return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
    }
    Ok(())
}
use std::sync::Arc;
