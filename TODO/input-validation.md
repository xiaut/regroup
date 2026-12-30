Input validation is presence-based, not format-based (audit.md "Critical 2"):

- Device/host names: `create_device_config` accepts names containing path-hostile characters (`/`, `\\`, `..`) — reject them in src/config/name.rs and src/config/validation.rs before the name is used as a directory or file name.
- SSH public keys: validate the actual OpenSSH wire format (`ssh-ed25519`/`ssh-rsa`/... + valid base64 + comment), not just non-empty, in src/ssh/public_key.rs.

Add unit tests for the rejected cases.

AGENTS.md §3–§4.
