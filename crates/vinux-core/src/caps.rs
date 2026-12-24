//! Linux file capabilities, as stored in the `security.capability` xattr.

/// The extended attribute that holds a file's capabilities.
pub const XATTR: &str = "security.capability";

/// Capability names in kernel order: the index is the capability number.
const NAMES: &[&str] = &[
    "cap_chown",
    "cap_dac_override",
    "cap_dac_read_search",
    "cap_fowner",
    "cap_fsetid",
    "cap_kill",
    "cap_setgid",
    "cap_setuid",
    "cap_setpcap",
    "cap_linux_immutable",
    "cap_net_bind_service",
    "cap_net_broadcast",
    "cap_net_admin",
    "cap_net_raw",
    "cap_ipc_lock",
    "cap_ipc_owner",
    "cap_sys_module",
    "cap_sys_rawio",
    "cap_sys_chroot",
    "cap_sys_ptrace",
    "cap_sys_pacct",
    "cap_sys_admin",
    "cap_sys_boot",
    "cap_sys_nice",
    "cap_sys_resource",
    "cap_sys_time",
    "cap_sys_tty_config",
    "cap_mknod",
    "cap_lease",
    "cap_audit_write",
    "cap_audit_control",
    "cap_setfcap",
    "cap_mac_override",
    "cap_mac_admin",
    "cap_syslog",
    "cap_wake_alarm",
    "cap_block_suspend",
    "cap_audit_read",
    "cap_perfmon",
    "cap_bpf",
    "cap_checkpoint_restore",
];

/// The capabilities a file grants to the process that executes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileCaps {
    /// Whether the permitted set is also raised into the effective set.
    pub effective: bool,
    pub permitted: u64,
    pub inheritable: u64,
    /// The user namespace owner the capabilities are limited to, if any.
    pub root_id: Option<u32>,
}

const REVISION_MASK: u32 = 0xff00_0000;
const EFFECTIVE_FLAG: u32 = 0x0000_0001;
const REVISION_2: u32 = 0x0200_0000;
const REVISION_3: u32 = 0x0300_0000;

/// `(revision, attribute length in bytes, 32-bit words per capability set)`.
const LAYOUTS: &[(u32, usize, usize)] = &[(0x0100_0000, 12, 1), (REVISION_2, 20, 2), (REVISION_3, 24, 2)];

/// The number of a capability given its name, in any letter case.
pub fn number(name: &str) -> Option<u8> {
    let name = name.to_ascii_lowercase();
    NAMES.iter().position(|known| *known == name).map(|index| index as u8)
}

/// Decodes a `security.capability` attribute (`struct vfs_cap_data`).
pub fn parse(raw: &[u8]) -> Option<FileCaps> {
    let word = |index: usize| {
        let bytes = raw.get(index * 4..index * 4 + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let magic = word(0)?;
    let (revision, length, words) =
        LAYOUTS.iter().find(|(revision, ..)| *revision == magic & REVISION_MASK)?;
    if raw.len() != *length {
        return None;
    }
    // The sets are interleaved as (permitted, inheritable) pairs, low word first.
    let set = |offset: usize| {
        (0..*words).try_fold(0u64, |set, i| Some(set | u64::from(word(offset + i * 2)?) << (32 * i)))
    };
    Some(FileCaps {
        effective: magic & EFFECTIVE_FLAG != 0,
        permitted: set(1)?,
        inheritable: set(2)?,
        root_id: if *revision == REVISION_3 { word(5) } else { None },
    })
}

/// The attribute for a file that should also grant `capability`, keeping
/// whatever valid capabilities it has now.
pub fn grant(existing: Option<&[u8]>, capability: u8) -> Vec<u8> {
    existing.and_then(parse).unwrap_or_default().with(capability).encode()
}

impl FileCaps {
    /// Whether executing the file gives the process this capability outright.
    pub fn grants(&self, capability: u8) -> bool {
        self.effective && self.permitted & (1u64 << capability) != 0
    }

    /// Adds a capability the way `setcap <name>+eip` does.
    pub fn with(mut self, capability: u8) -> Self {
        self.effective = true;
        self.permitted |= 1u64 << capability;
        self.inheritable |= 1u64 << capability;
        self
    }

    /// Encodes the attribute: revision 3 when limited to a namespace,
    /// revision 2 otherwise.
    pub fn encode(&self) -> Vec<u8> {
        let revision = if self.root_id.is_some() { REVISION_3 } else { REVISION_2 };
        let magic = revision | if self.effective { EFFECTIVE_FLAG } else { 0 };
        let halves = |set: u64| [set as u32, (set >> 32) as u32];
        let [permitted_low, permitted_high] = halves(self.permitted);
        let [inheritable_low, inheritable_high] = halves(self.inheritable);
        let words = [magic, permitted_low, inheritable_low, permitted_high, inheritable_high];
        words.into_iter().chain(self.root_id).flat_map(u32::to_le_bytes).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `getfattr -n security.capability -e hex` of a monado-service with
    /// `cap_sys_nice=eip`.
    const SYS_NICE_EIP: [u8; 20] = [0x01, 0, 0, 0x02, 0, 0, 0x80, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn knows_capability_numbers_by_name() {
        assert_eq!(number("cap_sys_nice"), Some(23));
        assert_eq!(number("CAP_SYS_NICE"), Some(23));
        assert_eq!(number("cap_checkpoint_restore"), Some(40));
        assert_eq!(number("cap_telepathy"), None);
    }

    #[test]
    fn reads_a_real_revision_2_attribute() {
        let caps = parse(&SYS_NICE_EIP).unwrap();

        assert!(caps.effective);
        assert!(caps.grants(23));
        assert!(!caps.grants(21));
    }

    #[test]
    fn a_permitted_capability_without_the_effective_flag_is_not_granted() {
        let mut raw = SYS_NICE_EIP;
        raw[0] = 0;

        assert!(!parse(&raw).unwrap().grants(23));
    }

    #[test]
    fn reads_capabilities_above_bit_31() {
        let mut raw = SYS_NICE_EIP;
        raw[12] = 0x80; // bit 7 of the high word: capability 39, cap_bpf

        assert!(parse(&raw).unwrap().grants(39));
    }

    #[test]
    fn reads_revision_1_and_3_layouts() {
        let rev1 = [0x01, 0, 0, 0x01, 0, 0, 0x80, 0, 0, 0, 0, 0];
        let mut rev3 = SYS_NICE_EIP.to_vec();
        rev3[3] = 0x03;
        rev3.extend([0, 0, 0, 0]); // root user id

        assert!(parse(&rev1).unwrap().grants(23));
        assert!(parse(&rev3).unwrap().grants(23));
    }

    #[test]
    fn encoding_reproduces_what_setcap_writes() {
        assert_eq!(FileCaps::default().with(23).encode(), SYS_NICE_EIP);
    }

    #[test]
    fn encoding_round_trips_every_field() {
        let caps = FileCaps {
            effective: true,
            permitted: 1 << 39 | 1 << 5,
            inheritable: 1 << 23,
            root_id: Some(1000),
        };

        assert_eq!(parse(&caps.encode()), Some(caps));
    }

    #[test]
    fn granting_starts_fresh_on_a_file_without_capabilities() {
        assert_eq!(grant(None, 23), SYS_NICE_EIP);
        assert_eq!(grant(Some(&[1, 2, 3]), 23), SYS_NICE_EIP);
    }

    #[test]
    fn granting_keeps_the_capabilities_already_there() {
        let net_admin = FileCaps::default().with(12).encode();

        let both = parse(&grant(Some(&net_admin), 23)).unwrap();

        assert!(both.grants(12));
        assert!(both.grants(23));
    }

    #[test]
    fn a_revision_1_attribute_is_rewritten_as_revision_2() {
        let rev1 = [0x01, 0, 0, 0x01, 0, 0, 0x80, 0, 0, 0, 0, 0];

        let rewritten = parse(&rev1).unwrap().encode();

        assert_eq!(rewritten.len(), 20);
        assert!(parse(&rewritten).unwrap().grants(23));
    }

    #[test]
    fn rejects_truncated_or_unknown_attributes() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&SYS_NICE_EIP[..10]), None);
        assert_eq!(parse(&[0x01, 0, 0, 0x09, 0, 0, 0x80, 0, 0, 0, 0, 0]), None);
    }
}
