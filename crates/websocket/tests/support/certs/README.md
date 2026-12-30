# Test certificates

The TLS tests trust `ca.pem` and use these certificates. Their keys protect
nothing. All of them are valid until the year 9999, so the tests do not expire.

| Certificate | Use | Names |
| --- | --- | --- |
| `server.pem` | Server | `localhost`, `127.0.0.1`, `::1` |
| `other.pem` | Server with another name | `other.test` |
| `client.pem` | Client of a mutual TLS server | `client.test` |

These commands made them with OpenSSL 3.4 or later. The key of the CA was
discarded, so run all of them to change any certificate.

```sh
key() { openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1"; }
dates="-not_before 20000101000000Z -not_after 99991231235959Z"
key ca.key
openssl req -x509 -new -key ca.key -subj "/CN=kelson test CA" $dates \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign" -out ca.pem

leaf() { # Pass the file name, subject, purpose and names in that order.
  key "$1.key"
  openssl req -x509 -new -key "$1.key" -CA ca.pem -CAkey ca.key -subj "/CN=$2" $dates \
    -addext "basicConstraints=critical,CA:FALSE" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=$3" -addext "subjectAltName=$4" -out "$1.pem"
}
leaf server "kelson test server" serverAuth "DNS:localhost,IP:127.0.0.1,IP:::1"
leaf other "kelson test other server" serverAuth "DNS:other.test"
leaf client "kelson test client" clientAuth "DNS:client.test"
rm ca.key
```
