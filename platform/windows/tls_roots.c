#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#define CERT_CHAIN_PARA_HAS_EXTRA_FIELDS
#include <windows.h>
#include <wincrypt.h>
#include <stdint.h>

#define ROOT_TIMEOUT_MS 3000u

// Google's own roots, which sign every host the app reaches through Blood's TLS.
static const uint8_t gts_r1[] = {
#embed "roots/gts_r1.cer"
};
static const uint8_t gts_r3[] = {
#embed "roots/gts_r3.cer"
};
static const uint8_t gts_r4[] = {
#embed "roots/gts_r4.cer"
};

static void request_root(HCERTSTORE store, const uint8_t *der, DWORD len) {
    PCCERT_CONTEXT cert = CertCreateCertificateContext(X509_ASN_ENCODING, der, len);
    if (!cert) return;
    PCCERT_CONTEXT known = CertFindCertificateInStore(store, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, cert, NULL);
    if (known) {
        CertFreeCertificateContext(known);
    } else {
        CERT_CHAIN_PARA para = { .cbSize = sizeof(para), .dwUrlRetrievalTimeout = ROOT_TIMEOUT_MS };
        PCCERT_CHAIN_CONTEXT chain = NULL;
        if (CertGetCertificateChain(NULL, cert, NULL, NULL, &para, 0, NULL, &chain)) CertFreeCertificateChain(chain);
    }
    CertFreeCertificateContext(cert);
}

// Windows installs most roots only when CryptoAPI first builds a chain to them, so a store that is
// merely listed lacks them on a new PC. Windows still decides which of these it trusts.
void ytm_win_request_roots(void) {
    HCERTSTORE store = CertOpenSystemStoreW(0, L"ROOT");
    if (!store) return;
    request_root(store, gts_r1, sizeof(gts_r1));
    request_root(store, gts_r3, sizeof(gts_r3));
    request_root(store, gts_r4, sizeof(gts_r4));
    CertCloseStore(store, 0);
}
