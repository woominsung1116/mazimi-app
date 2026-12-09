# OAuth test signing key

`oauth-test-only.private` and `oauth-test-only.jwks.json` are a matching fixture pair
used only by the Rust `#[cfg(test)]` OAuth verification tests. The private key is
intentionally part of this fixture and must never be used for authentication,
signing or token verification in any deployed environment. The production Google
OAuth handler downloads Google's public JWKS; it does not load these files.

`apple-test-only-es256.private` and `apple-test-only-es256.public` are a P-256 (ES256)
pair in the same role for the Sign in with Apple `client_secret` test. The Apple
identity-token tests reuse the RSA pair above. The production handler signs with the
`.p8` key from `APPLE_PRIVATE_KEY` and verifies Apple's public JWKS; it does not load
these files.
