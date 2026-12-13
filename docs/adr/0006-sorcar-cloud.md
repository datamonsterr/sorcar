# ADR-0006: Sorcar Cloud device enrollment, backup and relay

<!-- not a rule -->
Status: accepted (2026-12-13). M1 delivers this design only; cloud service code and a Sorcar
deployment are deferred. This ADR implements [ADR-0004 M1 item 6 and M3](0004-roadmap.md).
<!-- not a rule -->

## Context

SO mesh is the independently usable machine network and remains the source of truth for live
machine membership, account definitions in active use, login holders and run routing. Sorcar Cloud
is an optional rendezvous and encrypted-backup service. It remembers a user's mesh identity so an
authorized new device can enroll by signing in, stores a versioned backup of account definitions,
and can relay mesh traffic when direct paths fail. It is not a dependency for creating, joining,
or using a mesh; a cloud outage does not disable direct SO mesh use.

<!-- not a rule -->
M1 ships the SO mesh independently and this ADR only. Pairing expansion and implementation are
deferred to M3 planning. References: SO mesh specification and ADRs 0022–0025 (upstream); Orca's
`cloud/` and `mobile/` implementations (read-only precedent). These references inform roles and
flows, not a requirement to adopt their deployment or protocols.

## Decision

### Identity and device enrollment

<!-- not a rule -->
1.
   Cloud sign-in authenticates a Sorcar account, but is not itself authority to join a mesh. Every
   device has a locally generated device keypair. A device already authenticated as a member of
   the target SO mesh must approve enrollment by reviewing and confirming the new device's
   identity/key fingerprint through an authenticated mesh operation. The new device receives
   mesh credentials only through SO's authenticated membership protocol. Cloud account access,
   email access, or possession of a backup alone cannot create mesh membership.
2. Enrollment is explicit and opt-in. Display the requesting device, target mesh identity, and
   approval outcome on both sides. Bind approval to the exact device key and mesh; expire and
   consume each request once. Cloud may rendezvous the request but cannot approve it or mint mesh
   credentials. If no current authorized member is reachable, enrollment waits or fails closed.
<!-- not a rule -->
3.
   Recovery when every authorized device is lost is not an account-password reset. No cloud-only
   recovery path silently reconstitutes membership or bypasses mesh authorization. Recovery must
   use an explicitly configured recovery credential or a separately approved, auditable process
   chosen in future implementation planning. If none exists, mesh membership and encrypted backup
   are unrecoverable; communicate that consequence during setup.

### Account-definition backup

<!-- not a rule -->
4.
   Back up only SO account definitions/configuration needed to recreate accounts: provider and
   model identifiers, non-secret settings, and stable metadata. Exclude API keys, OAuth tokens,
   cookies, refresh tokens, sessions, credential-store references that resolve to secrets, and
   all other live login material. The active login remains on exactly one SO machine according to
   mesh holder rules; restoring a definition does not restore or move a login.
5. Encrypt and authenticate the backup on the client before upload using a standard, reviewed
   authenticated-encryption construction and a versioned envelope. Use established libraries and
   protocols (for example, a libsodium/XChaCha20-Poly1305 or an equivalent reviewed platform AEAD
   construction); do not design a new cipher, key exchange, KDF, or signature scheme. The envelope
   carries format version, account/mesh scope, key epoch, nonce, ciphertext, and authenticated
   metadata. Cloud stores opaque ciphertext and minimal routing/version metadata. The client
   rejects unknown versions, invalid authentication, rollback to an older trusted version, and
   malformed payloads; migration is explicit and preserves the prior recoverable version until
   confirmed. A server-supplied version is not an authoritative high-water mark: an enrolled or
   first-recovery device learns the trusted version and key epoch from an authenticated current mesh
   member or verified recovery material. Without that anchor, show rollback uncertainty and require
   explicit user choice to inspect/restore, or refuse authoritative restore; never imply freshness.
<!-- not a rule -->
6.
   Separate cloud sign-in credentials from backup decryption keys. Backup keys are generated and
   held by the user's devices; the service never receives plaintext keys or plaintext account
   definitions. Device-to-device key transfer uses the authenticated mesh channel or a standard
   authenticated key agreement with user-visible verification. Do not derive the backup key from
   a cloud password alone. A recovery key, if offered, must be high entropy, shown once, confirmed
   by the user and stored offline by them; cloud password reset cannot decrypt backups.
7. Key rotation creates a new key epoch and a newly encrypted backup. Existing authorized devices
   receive the new key through an authenticated channel; revoke lost devices and stop accepting
   their epoch before relying on the rotated backup. Rotation cannot revoke plaintext or keys
   already copied by a compromised device. Deletion removes cloud ciphertext and account metadata
   and invalidates server-side device sessions; explain that deletion cannot erase offline copies
   or guarantee immediate physical erasure from provider backups. Device removal and backup
   deletion are separate, explicit actions.

### Relay and trust boundaries

<!-- not a rule -->
8.
   Attempt direct SO mesh connectivity first. When unavailable, an optional Sorcar relay forwards
   SO's end-to-end encrypted transport without terminating it. Reuse SO's authenticated mesh
   identity and established transport security; do not create a parallel trust root, plaintext
   proxy, or second account authority. Relay fallback is integrated as a transport path so callers
   do not need a separate cloud-specific data protocol. Whether relay is available, regioned, or
   user-hosted is a deployment decision for M3, not assumed here.
9. Cloud identity/rendezvous can observe account and device identifiers, connection timing,
   endpoint/IP information, traffic volume, and which peers seek each other. A relay operator can
   drop, delay, reorder, replay, or correlate traffic and deny service. End-to-end authentication
   and encryption must prevent it from reading payloads, forging mesh membership, or changing
   accepted messages. Minimize identifiers and retention; document unavoidable metadata before
   launch. Do not promise traffic-analysis resistance.
10. Trust boundaries are: (a) local device OS and its key storage, (b) SO mesh membership and
    transport, (c) Sorcar Cloud identity/rendezvous and ciphertext storage, and (d) relay network
    operator. Compromise of a device can expose keys and local plaintext. Compromise of cloud
    credentials alone cannot join the mesh or decrypt backups. Compromise of cloud or relay
    infrastructure can expose metadata and cause denial of service, but not plaintext or valid
    membership absent compromise of an authorized device/SO protocol.

### Fencing, offline behavior and failure

11. Account takeover or moving a login from an unavailable holder requires verified fencing
    evidence that the former holder can no longer use the credential or act as holder. Mere
    network unreachability, timeout, cloud sign-in, or an SO `--force` option is insufficient.
    Until fencing is verified, block takeover and preserve the single-holder invariant, even if
    this reduces availability. Surface the reason and recovery steps; do not silently mint or
    copy a login.
<!-- not a rule -->
12.
    Direct mesh operations continue when cloud sign-in, backup, rendezvous, or relay is offline,
    provided direct SO paths and valid local credentials remain. Without cloud, a new device can
    use SO's direct invite/join flow. A cloud outage blocks cloud-assisted enrollment, backup
    upload/download and relay-only paths; it does not block existing direct members. Queue only
    versioned ciphertext backup updates locally and report their pending status. Never queue
    membership approval, key revocation, or account takeover as if it succeeded. On reconnect,
    reconcile versions with authenticated conflict handling; never overwrite a newer accepted
    version silently.
<!-- not a rule -->
13.
    If all direct paths fail and relay is unavailable, the peer is unreachable. Fail closed for
    membership, restore, key changes, and holder takeover. Preserve local state and offer retry or
    direct invite instructions. If ciphertext is corrupt, has an unknown version, or fails
    authentication, reject it without partial restore. If recovery material is lost, report that
    encrypted backup cannot be decrypted; support cannot recover it.

## Established protocol comparison

<!-- not a rule -->
The design follows the separation found in established systems: WireGuard-style device keys and
authenticated peers for the data plane; Tailscale/Headscale-style coordination versus encrypted
peer traffic for rendezvous; and Signal-style device verification and explicit linked-device
authorization. For storage it uses a versioned AEAD envelope rather than a novel cryptosystem.
These are comparisons of roles and security properties, not a decision to adopt a named service,
wire protocol, or key-management implementation. SO's mesh transport and membership protocol
remain authoritative for SO peers; M3 implementation must verify their concrete guarantees before
binding Sorcar Cloud to them.

## Future implementation validation criteria

Before a service or client ships, demonstrate all of the following in automated tests and a
reviewed threat model:

<!-- not a rule -->
- A clean install uses SO mesh invite/join and completes useful direct mesh work with cloud
  disabled, unreachable, and unconfigured; no Sorcar cloud deployment is required.
- Cloud sign-in without approval from an authenticated member cannot enroll a device, obtain mesh
  credentials, or restore membership. Approval is bound to one device key and mesh, one-use and
  expiring; replay, substitution and stale approval tests fail closed.
- A serialized backup fixture contains account definitions but no secret values or live login
  material. Cloud-side inspection, logs and support tooling reveal only ciphertext and approved
  metadata. Tampering, wrong keys, unknown schema versions and rollback are rejected.
- Restore produces definitions only and never creates, copies, or transfers a live login. Holder
  identity remains governed by SO and a fenced move is required for takeover.
- Key rotation, lost-device revocation, recovery-key loss, cloud password reset, explicit backup
  deletion, logout and account deletion have documented state transitions and tests. A cloud
  password reset cannot decrypt data; deleted data is no longer served, with retention limits
  disclosed.
- Direct-to-relay fallback preserves SO end-to-end authentication and encryption. A relay test
  operator can observe only documented metadata and cannot read or forge payloads; replay,
  truncation, tampering and relay outage tests fail safely.
- Partition and outage tests cover cloud down, relay down, only direct path, no path, stale offline
  backup, concurrent backup versions, unreachable holder and unverified fencing. No unsafe
  takeover occurs; user-visible status distinguishes pending, failed and completed operations.
- Protocol selection, key storage, recovery policy, account-definition schema, metadata/retention,
  relay operation and any mobile push behavior are reviewed before M3 implementation. No
  infrastructure provider, hosting topology, or account recovery policy is presumed by this ADR.

## Consequences

<!-- not a rule -->
- M1 scope remains SO mesh plus this accepted ADR. Cloud service, desktop cloud UI, mobile pairing,
  and deployment configuration are deferred; direct mesh stays independently usable.
- Cloud-assisted convenience depends on authorized-device availability or deliberate recovery
  material. Loss of all authorized devices and recovery material can mean permanent loss of
  membership and backup access.
- Verified fencing intentionally favors single-holder safety over availability during partitions.
- M3 must resolve implementation-specific infrastructure and recovery choices and verify SO
  transport guarantees before shipping; this ADR does not authorize a deployment design.
