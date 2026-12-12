//! Byte scanner for Orca's OSC shell-ready marker and one-shot startup input gate.

/// Output and input decisions produced while scanning shell output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadyDecision {
    /// Bytes safe to pass to the terminal output consumer.
    pub output: Vec<u8>,
    /// True when the shell-ready marker was observed.
    pub ready: bool,
    /// Startup input released by this observation or timeout.
    pub startup_input: Option<Vec<u8>>,
}

/// Incremental OSC 777 startup barrier; it can be used without spawning a PTY.
#[derive(Clone, Debug)]
pub struct ShellReadyBarrier {
    command: Vec<u8>,
    held: Vec<u8>,
    matched_prefix: usize,
    pending: bool,
}

/// OSC prefix a shell integration prints (followed by BEL) when its first prompt is ready.
pub const SHELL_READY_MARKER_PREFIX: &[u8] = MARKER;
const MARKER: &[u8] = b"\x1b]777;sorcar-shell-ready";

impl ShellReadyBarrier {
    /// Create a barrier that submits `command` with CR once ready.
    ///
    /// As Orca's `buildStartupCommandSubmission`: a trailing terminator is replaced and
    /// interior newlines become CR, because LF is Ctrl+J, which Windows consoles (`cmd.exe`
    /// under ConPTY) do not treat as Enter, while a Unix pty maps CR to Enter as well.
    pub fn new(command: String) -> Self {
        let body = command
            .strip_suffix("\r\n")
            .or_else(|| command.strip_suffix('\r'))
            .or_else(|| command.strip_suffix('\n'))
            .unwrap_or(&command);
        let mut command = body.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
        command.push(b'\r');
        Self {
            command,
            held: Vec::new(),
            matched_prefix: 0,
            pending: true,
        }
    }

    /// Whether the startup command is still waiting for readiness or timeout.
    pub fn is_pending(&self) -> bool {
        self.pending
    }

    /// Feed bytes from the PTY, removing a complete readiness marker.
    pub fn ingest(&mut self, bytes: &[u8]) -> ReadyDecision {
        if !self.pending {
            return ReadyDecision {
                output: bytes.to_vec(),
                ..ReadyDecision::default()
            };
        }
        let mut output = Vec::with_capacity(bytes.len());
        for (index, byte) in bytes.iter().copied().enumerate() {
            if self.matched_prefix < MARKER.len() {
                if byte == MARKER[self.matched_prefix] {
                    self.held.push(byte);
                    self.matched_prefix += 1;
                } else {
                    output.append(&mut self.held);
                    self.matched_prefix = 0;
                    if byte == MARKER[0] {
                        self.held.push(byte);
                        self.matched_prefix = 1;
                    } else {
                        output.push(byte);
                    }
                }
            } else if byte == 0x07 {
                self.held.clear();
                self.matched_prefix = 0;
                output.extend_from_slice(&bytes[index + 1..]);
                self.pending = false;
                return ReadyDecision {
                    output,
                    ready: true,
                    startup_input: Some(std::mem::take(&mut self.command)),
                };
            } else {
                output.append(&mut self.held);
                self.matched_prefix = 0;
                if byte == MARKER[0] {
                    self.held.push(byte);
                    self.matched_prefix = 1;
                } else {
                    output.push(byte);
                }
            }
        }
        ReadyDecision {
            output,
            ..ReadyDecision::default()
        }
    }

    /// Release startup input once when the timeout expires; no Ctrl-U is sent.
    pub fn timeout(&mut self) -> Option<Vec<u8>> {
        self.timeout_decision().startup_input
    }

    /// Resolve a timeout, returning any incomplete marker bytes to visible output.
    pub fn timeout_decision(&mut self) -> ReadyDecision {
        if !self.pending {
            return ReadyDecision::default();
        }
        self.pending = false;
        self.matched_prefix = 0;
        ReadyDecision {
            output: std::mem::take(&mut self.held),
            startup_input: Some(std::mem::take(&mut self.command)),
            ..ReadyDecision::default()
        }
    }

    /// Flush an incomplete marker prefix after the output stream ends.
    pub fn finish(&mut self) -> Vec<u8> {
        self.pending = false;
        self.matched_prefix = 0;
        std::mem::take(&mut self.held)
    }
}
