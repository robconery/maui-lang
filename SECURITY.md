# Security

Maui is experimental and v0. Deployed operations have **no authentication yet**, so please don't put anything sensitive behind a Maui Worker.

## Reporting a vulnerability

Please don't open a public issue for a security problem. Use GitHub's private reporting instead: go to the [Security tab](https://github.com/robconery/maui-lang/security) and choose **Report a vulnerability**. I'll reply as soon as I can.

Things I especially want to hear about:

- Generated Worker code that lets a request change stored data in a way the module's contract forbids.
- A way for compiled WebAssembly to reach anything other than the ports it declared.
- Anything that could leak the Cloudflare API token `maui deploy` reads from the keychain.

## Supported versions

Only the latest commit on `main`.
