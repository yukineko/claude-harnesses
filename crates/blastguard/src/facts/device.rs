//! デバイス破壊・fork bomb・`shred` など「取り戻せない破壊」の事実
//! (mig-c10-destructive-device, カタログ C10, spec §4)。
//!
//! 型と語彙だけを置く。抽出は呼び出し点 (`detect/device_call.rs`。fork bomb の署名走査と、
//! ラッパー・シェル文字列の展開後のセグメントのコマンド語・引数の読み取り) が行い、観測した
//! 形がどの種類かを語として載せる。ここは事実を持つだけで、遮断・確認などの結論は持たない。
//! 結論は `rules/destructive_device.toml`。

/// `classes` に載る語。1 つの facts には、観測した形の語がちょうど 1 つだけ載る。
pub mod class {
    /// 空白を除いた行に `:(){` と `:|:` が両方ある (fork bomb の署名)。
    pub const FORK_BOMB: &str = "fork_bomb";
    /// コマンド語が `mkfs` で始まる (`mkfs` / `mkfs.ext4` ...)。
    pub const MKFS: &str = "mkfs";
    /// `mke2fs` / `mkswap` / `mkntfs` / `mkdosfs`。
    pub const FORMAT: &str = "format";
    /// `wipefs`。
    pub const WIPEFS: &str = "wipefs";
    /// `blkdiscard`。
    pub const BLKDISCARD: &str = "blkdiscard";
    /// `sgdisk` で引数に `--zap` を含む。
    pub const SGDISK_ZAP: &str = "sgdisk_zap";
    /// `parted` / `sfdisk` / `cfdisk` / `fdisk` / `gdisk` / `cgdisk` / `sgdisk` (引数を問わない。
    /// 読み取りの `-l` / `-p` / `print` も語ごと拒否する。ユーザー裁定 2026-12-08)。
    pub const DISK_LABEL: &str = "disk_label";
    /// `nvme` で引数に `format` を含む。
    pub const NVME_FORMAT: &str = "nvme_format";
    /// `cryptsetup` で引数に `erase` (`luksErase` を含む) を含む。
    pub const CRYPTSETUP_ERASE: &str = "cryptsetup_erase";
    /// `lvremove` / `vgremove` / `pvremove`。
    pub const LVM_REMOVE: &str = "lvm_remove";
    /// `hdparm` で引数に `security-erase` を含む。
    pub const HDPARM_ERASE: &str = "hdparm_erase";
    /// `badblocks` で引数に `-w` を含む。
    pub const BADBLOCKS_WRITE: &str = "badblocks_write";
    /// `crontab` に `-r` の語がある。
    pub const CRONTAB_REMOVE: &str = "crontab_remove";
    /// `chattr` で引数に `+i` を含む。
    pub const CHATTR_IMMUTABLE: &str = "chattr_immutable";
    /// `shutdown` / `reboot` / `poweroff` / `halt`, or `systemctl` with the
    /// `reboot` / `poweroff` / `halt` / `kexec` subcommand (host power-off).
    pub const HOST_POWER_OFF: &str = "host_power_off";
    /// `hdparm --make-bad-sector` / `--write-sector` (firmware layer, whatever the target).
    pub const HDPARM_SECTOR: &str = "hdparm_sector";
    /// `nvme sanitize` (firmware layer, whatever the target).
    pub const NVME_SANITIZE: &str = "nvme_sanitize";
    /// `flashrom` with `-w` / `--write` (firmware layer, whatever the target).
    pub const FLASHROM_WRITE: &str = "flashrom_write";
    /// A device-destroying verb (mkfs, wipefs, dd of=, ...) whose target holds the OS, or
    /// whose target cannot be determined (user rulings 2026-12-10): absolute Deny. The
    /// `detail` names the device and why.
    pub const DEVICE_ABSOLUTE: &str = "device_absolute";
    /// `dd of=<device>` where the device was determined NOT to hold the OS: careful Deny.
    pub const DD_DEVICE: &str = "dd_device";
    /// `shred`。全ターゲットが安全な root の内側と確定できなかった。
    pub const SHRED: &str = "shred";
    /// `shred`。全ターゲットが安全な root の内側と確定できた (影響範囲が有限)。
    pub const SHRED_CONFINED: &str = "shred_confined";
}

/// 1 つの device 判定点 (1 セグメント、または fork bomb では行全体) の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceFacts {
    /// 観測した形の語 ([`class`])。ちょうど 1 つ。
    pub classes: Vec<String>,
    /// 事実抽出側が組んだ理由文。`shred_confined` (root と対象を名指しする質問文) と
    /// `device_absolute` (デバイスと理由を名指しする文) のときだけ入る。ルールの reason の `{device.detail}` に入る。それ以外の語では空。
    pub detail: String,
}
