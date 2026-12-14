use std::{mem::size_of, ptr, slice, sync::Arc};

use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, Error, OtherError};
use windows_sys::Win32::{
    Foundation::{
        CERT_E_CN_NO_MATCH, CERT_E_EXPIRED, CERT_E_INVALID_NAME, CERT_E_UNTRUSTEDROOT,
        CERT_E_WRONG_USAGE, CRYPT_E_REVOKED, FILETIME,
    },
    Security::Cryptography::{
        CertAddEncodedCertificateToStore, CertCloseStore, CertFreeCertificateChain,
        CertFreeCertificateContext, CertGetCertificateChain, CertOpenStore,
        CertSetCertificateContextProperty, CertVerifyCertificateChainPolicy,
        HTTPSPolicyCallbackData, HTTPSPolicyCallbackData_0, AUTHTYPE_SERVER,
        CERT_CHAIN_CACHE_END_CERT, CERT_CHAIN_CONTEXT, CERT_CHAIN_PARA,
        CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS, CERT_CHAIN_POLICY_PARA,
        CERT_CHAIN_POLICY_SSL, CERT_CHAIN_POLICY_STATUS,
        CERT_CHAIN_REVOCATION_ACCUMULATIVE_TIMEOUT, CERT_CHAIN_REVOCATION_CHECK_END_CERT,
        CERT_CONTEXT, CERT_OCSP_RESPONSE_PROP_ID, CERT_SET_PROPERTY_IGNORE_PERSIST_ERROR_FLAG,
        CERT_STORE_ADD_ALWAYS, CERT_STORE_DEFER_CLOSE_UNTIL_LAST_FREE_FLAG, CERT_STORE_PROV_MEMORY,
        CERT_USAGE_MATCH, CRYPT_INTEGER_BLOB, CTL_USAGE, HCERTSTORE, USAGE_MATCH_TYPE_AND,
        X509_ASN_ENCODING,
    },
};

struct Store(HCERTSTORE);
struct Certificate(*mut CERT_CONTEXT);
struct Chain(*mut CERT_CHAIN_CONTEXT);

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { CertCloseStore(self.0, 0) };
    }
}

impl Drop for Certificate {
    fn drop(&mut self) {
        unsafe { CertFreeCertificateContext(self.0) };
    }
}

impl Drop for Chain {
    fn drop(&mut self) {
        unsafe { CertFreeCertificateChain(self.0) };
    }
}

fn system_error() -> Error {
    Error::Other(OtherError(Arc::new(std::io::Error::last_os_error())))
}

impl Store {
    fn new() -> Result<Self, Error> {
        // The store is in-memory and owns references to the imported certificates.
        let store = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_MEMORY,
                0,
                0,
                CERT_STORE_DEFER_CLOSE_UNTIL_LAST_FREE_FLAG,
                ptr::null(),
            )
        };
        if store.is_null() {
            return Err(system_error());
        }
        Ok(Self(store))
    }

    fn add(&self, der: &[u8]) -> Result<Certificate, Error> {
        let length = u32::try_from(der.len())
            .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?;
        let mut context = ptr::null_mut();
        let ok = unsafe {
            CertAddEncodedCertificateToStore(
                self.0,
                X509_ASN_ENCODING,
                der.as_ptr(),
                length,
                CERT_STORE_ADD_ALWAYS,
                &mut context,
            )
        };
        if ok == 0 || context.is_null() {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        Ok(Certificate(context))
    }
}

pub(super) fn verify_chain(
    leaf: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    server: &ServerName<'_>,
    ocsp: &[u8],
    now: UnixTime,
) -> Result<(), Error> {
    let store = Store::new()?;
    let leaf = store.add(leaf.as_ref())?;
    for certificate in intermediates {
        store.add(certificate.as_ref())?;
    }
    if !ocsp.is_empty() {
        let response = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(ocsp.len())
                .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?,
            pbData: ocsp.as_ptr().cast_mut(),
        };
        let ok = unsafe {
            CertSetCertificateContextProperty(
                leaf.0,
                CERT_OCSP_RESPONSE_PROP_ID,
                CERT_SET_PROPERTY_IGNORE_PERSIST_ERROR_FLAG,
                ptr::from_ref(&response).cast(),
            )
        };
        if ok == 0 {
            return Err(system_error());
        }
    }

    let mut usage = [c"1.3.6.1.5.5.7.3.1".as_ptr().cast_mut().cast::<u8>()];
    let parameters = CERT_CHAIN_PARA {
        cbSize: size_of::<CERT_CHAIN_PARA>() as u32,
        RequestedUsage: CERT_USAGE_MATCH {
            dwType: USAGE_MATCH_TYPE_AND,
            Usage: CTL_USAGE {
                cUsageIdentifier: 1,
                rgpszUsageIdentifier: usage.as_mut_ptr(),
            },
        },
        dwUrlRetrievalTimeout: 10_000,
        ..Default::default()
    };
    let ticks = now
        .as_secs()
        .saturating_add(11_644_473_600)
        .saturating_mul(10_000_000);
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut context = ptr::null_mut();
    let flags = CERT_CHAIN_CACHE_END_CERT
        | CERT_CHAIN_REVOCATION_CHECK_END_CERT
        | CERT_CHAIN_REVOCATION_ACCUMULATIVE_TIMEOUT;
    // A null chain engine selects the Windows current-user store and policy.
    let ok = unsafe {
        CertGetCertificateChain(
            ptr::null_mut(),
            leaf.0,
            &time,
            store.0,
            &parameters,
            flags,
            ptr::null(),
            &mut context,
        )
    };
    if ok == 0 || context.is_null() {
        return Err(system_error());
    }
    let chain = Chain(context);
    chain.verify_server_policy(server)?;
    chain.verify_root_policy()
}

impl Chain {
    fn verify_server_policy(&self, server: &ServerName<'_>) -> Result<(), Error> {
        let mut server_name: Vec<u16> = server.to_str().encode_utf16().chain([0]).collect();
        let mut ssl = HTTPSPolicyCallbackData {
            Anonymous: HTTPSPolicyCallbackData_0 {
                cbSize: size_of::<HTTPSPolicyCallbackData>() as u32,
            },
            dwAuthType: AUTHTYPE_SERVER,
            pwszServerName: server_name.as_mut_ptr(),
            ..Default::default()
        };
        let policy = CERT_CHAIN_POLICY_PARA {
            cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
            dwFlags: CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS,
            pvExtraPolicyPara: ptr::from_mut(&mut ssl).cast(),
        };
        let mut status = CERT_CHAIN_POLICY_STATUS {
            cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, self.0, &policy, &mut status)
        };
        if ok == 0 {
            return Err(system_error());
        }
        if status.dwError == 0 {
            return Ok(());
        }
        Err(Error::InvalidCertificate(match status.dwError as i32 {
            CERT_E_CN_NO_MATCH | CERT_E_INVALID_NAME => CertificateError::NotValidForName,
            CERT_E_EXPIRED => CertificateError::Expired,
            CERT_E_UNTRUSTEDROOT => CertificateError::UnknownIssuer,
            CERT_E_WRONG_USAGE => CertificateError::InvalidPurpose,
            CRYPT_E_REVOKED => CertificateError::Revoked,
            code => CertificateError::Other(OtherError(Arc::new(
                std::io::Error::from_raw_os_error(code),
            ))),
        }))
    }

    fn verify_root_policy(&self) -> Result<(), Error> {
        // The arrays and their certificate contexts are owned by this chain,
        // which remains alive for the entire walk.
        unsafe {
            let chain = &*self.0;
            if chain.cChain == 0 || chain.rgpChain.is_null() {
                return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
            }
            for simple in slice::from_raw_parts(chain.rgpChain, chain.cChain as usize) {
                let simple = simple
                    .as_ref()
                    .ok_or(Error::InvalidCertificate(CertificateError::UnknownIssuer))?;
                if simple.cElement == 0 || simple.rgpElement.is_null() {
                    return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
                }
                for element in slice::from_raw_parts(simple.rgpElement, simple.cElement as usize) {
                    let certificate = element
                        .as_ref()
                        .and_then(|element| element.pCertContext.as_ref())
                        .ok_or(Error::InvalidCertificate(CertificateError::BadEncoding))?;
                    if certificate.pbCertEncoded.is_null() || certificate.cbCertEncoded == 0 {
                        return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
                    }
                    let der = slice::from_raw_parts(
                        certificate.pbCertEncoded,
                        certificate.cbCertEncoded as usize,
                    );
                    if super::distrusted_root(der) {
                        return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
                    }
                }
            }
        }
        Ok(())
    }
}
