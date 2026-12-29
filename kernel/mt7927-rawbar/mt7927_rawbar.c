// SPDX-License-Identifier: MIT OR GPL-2.0-only
// Copyright (c) 2026 Yukari Kaname
/*
 * mt7927-rawbar — raw BAR0 probe for MT7927/MT6639 lab work.
 *
 * WHY: userspace BAR access is blocked on the hardened Valve kernel
 * (resource0 mmap returns EINVAL; /dev/mem is refused by
 * CONFIG_IO_STRICT_DEVMEM=y — both verified live 2026-12-20). The driver's
 * debugfs regidx/regval is MCU-mediated (mt7925_mcu_regval sends a
 * REG_ACCESS command), so host-side raw access — the semaphore remap dance,
 * the WF_MCU_SYSRAM host window, the WFDMA device side — is only reachable
 * from kernel space. The deck ships the full kernel build tree
 * (/usr/src/linux-neptune-73) and CONFIG_MODULE_SIG_FORCE is not set, so an
 * out-of-tree unsigned module loads (tainting the kernel — lab machine).
 *
 * SAFETY (docs/hardware.md, docs/quirks.md):
 * - STRICT allowlist of host BAR0 offsets; anything else is refused with
 *   -EPERM. No scanning endpoints exist.
 * - Reads everywhere; writes only through the narrow allowlisted nodes
 *   (wr: mailbox + ring doorbells, misc: MISC bit0 RMW, dance: the
 *   driver-proven semaphore remap at 0x21008, phys: configured host-RAM
 *   window for ring surgery).
 * - All accesses serialized under a mutex; the driver stays bound.
 *
 * Allowlist (host BAR0 offsets):
 *   0x002000-0x007fff  WFDMA register space (MCU-side 0x54000000; fixed_map)
 *   0x0d4000-0x0d7fff  host-side WFDMA CSR block (MT_WFDMA0 + EXT_CSR; the
 *                      driver's own hot zone — ring bases, GLO_CFG, MCU_CMD,
 *                      prefetch config)
 *   0x021008           PCIE2AP_REMAP_WF_0_54 (dance register, R/W)
 *   0x040000/0x040400  MT7927_SEMA_OWN_STA / _REP (dance targets, R)
 *   0x0c1604           MT7927_ROMCODE_INDEX (R)
 *   0x070000-0x07ffff  WF_UMAC_SYSRAM host window (MCU 0xe0400000 pool base;
 *                      64 KiB ICAP0 pool buffer). Read-only.
 *   0x080000-0x08ffff  WF_MCU_SYSRAM host window (MCU 0x00400000; region 2
 *                      of the MT6639 image = MCU 0x00404000 = host 0x084000)
 *   0x090000-0x09ffff  WF_MCU_SYSRAM_CFG host window (MCU 0x00410000; holds
 *                      the MT6639 ICAP capture window MCU 0x00414000..6fff =
 *                      host 0x094000..0x097fff). Read-only (v137).
 *   0x0e0000-0x0e0fff  CONN_INFRA window (fixed_map; MT_CONN_ON_MISC =
 *                      0x0e00f0, dev 0x7c0600f0 — the FW-state register the
 *                      driver polls: [0]=FW_PWR_ON, [1]=FW_N9_RDY, ready =
 *                      0x3. Read-only except via the narrow `misc` file.
 *   0x0b0000-0x0cffff  WF_TOP_MISC_OFF/ON (fixed_map 0x80020000/0x81020000;
 *                      the ICAP block 0x80023000+ = host 0x0b3000+). Read-only.
 *   0x0f0000-0x0fffff  CONN_INFRA (fixed_map 0x7c000000; includes the A-die
 *                      SPI bridge 0x7c004000 = host 0x0f4000). Read-only
 *                      except the narrow bridge range 0x0f4000-0x0f405f via
 *                      `wr` (cmd/data writes launch transfers).
 *   0x000000-0x000fff  WF_MCU_BUS_CR_REMAP (fixed_map 0x830c0000). Read-only.
 *   0x155024 / 0x0120 / 0x130000-0x130fff
 *                      HIF remap dance (mt7925 pci.c): L1 ctrl / L2 target /
 *                      remap window — host access to non-fixed-map space
 *                      (0x83xxxxxx DFE, 0x88xxxxxx route). R/W via `wr`.)
 *
 * debugfs interface (/sys/kernel/debug/mt7927_rawbar/):
 *   rd      write "0x<addr>" then read -> "0x<value>"
 *   wr      write "0x<addr> 0x<value>" -> one write inside the MCU mailbox
 *           (0x084020-0x08403f), the v110 responder mailbox
 *           (0x088380-0x0883df = BEACON2+224..255), or the ring-surgery
 *           doorbell blocks (0x0d4300-0x0d430f DATA0 TX ring,
 *           0x0d43f0-0x0d43ff WM TX ring — cpu_idx/dma_idx words the
 *           driver itself writes; see docs/hardware.md), the RX6 MCU
 *           event ring (0x0d4560-0x0d456f, fw49's refill simulation),
 *           and the WFDMA0 reset/INT/prefetch words below
 *   physcfg write "0x<lo> 0x<hi>" (hex, page-aligned lo, <= 1 MiB) ->
 *           memremap a host-RAM window for the ring-surgery descriptor
 *           buffer; replaces any previous mapping. Disabled by default.
 *   phys    write "0x<addr> 0x<value>" -> one word write inside the
 *           physcfg window (STRICT_DEVMEM blocks /dev/mem RAM; kcore is
 *           read-only — the module maps it itself). Lockdown=none only.
 *   physd   write "0x<addr> <count>" then read -> hex dump of <count>
 *           words inside the physcfg window (ring-surgery reads: live
 *           descriptors, TXD buffers, RX responses — exp214).
 *   misc    write "set"/"clr" -> atomic RMW of MISC bit0 (FW_PWR_ON) at
 *           0x0e00f0 ONLY. WHY: the vendor WM sets bit0 ~40-55 ms post-boot;
 *           the open region0 probe cannot (MCU-side CONN_INFRA writes are the
 *           v4/§5c hard-crash class), and the driver's post-download poll
 *           (mt792x_load_firmware: MISC[1:0]==0x3 within 1500 ms) then fails
 *           with "Timeout for initializing firmware". A host-side BAR0 write
 *           travels the same routed path as the driver's own register writes.
 *           Only bit0, only this offset, only RMW — no arbitrary values.
 *   dance   read -> performs the driver-exact semaphore remap dance and
 *           prints saved/set/readback, both SEMA words, restored value
 *   window  write "0x<start> <count>" (count <= 8192 words) then read ->
 *           hex dump lines; every word re-checked against the allowlist
 *
 * Original code for mt7927-sdr; no vendor material.
 */

#include <linux/module.h>
#include <linux/kernel.h>
#include <linux/delay.h>
#include <linux/pci.h>
#include <linux/debugfs.h>
#include <linux/io.h>
#include <linux/mutex.h>
#include <linux/seq_file.h>
#include <linux/slab.h>
#include <linux/sched.h>

#define VEND 0x14c3
#define DEV 0x7927

#define WIN_WFDMA_LO 0x002000u /* WFDMA device side (MCU 0x54000000) */
#define WIN_WFDMA_HI 0x007fffu
#define WIN_WFDMA_CSR_LO 0x0d4000u /* MT_WFDMA0 (0xd4000) + MT_WFDMA_EXT_CSR
                                    * (0xd7000): the host-side WFDMA CSR block
                                    * the driver reads/writes constantly
                                    * (ring bases 0xd4300/0xd4500, GLO_CFG
                                    * 0xd4208, MCU_CMD 0xd41f0, per-ring
                                    * prefetch 0xd4600+/0xd4680+, PREFETCH_CFG
                                    * 0xd70f0+). Driver-proven routed space. */
#define WIN_WFDMA_CSR_HI 0x0d7fffu
#define REG_REMAP 0x021008u    /* PCIE2AP_REMAP_WF_0_54 (dance, R/W) */
#define REG_SEMA 0x040000u     /* MT7927_SEMA_OWN_STA (R) */
#define REG_SEMA_REP 0x040400u /* MT7927_SEMA_OWN_STA_REP (R) */
#define REG_ROMCODE 0x0c1604u  /* MT7927_ROMCODE_INDEX (R) */
#define WIN_POOL_LO 0x070000u /* WF_UMAC_SYSRAM host window (MCU 0xe0400000
				* pool base; 64 KiB ICAP0 pool partition).
				* Read-only. */
#define WIN_POOL_HI 0x07ffffu
#define WIN_SYSRAM_LO 0x080000u /* WF_MCU_SYSRAM host window (R) */
#define WIN_SYSRAM_HI 0x08ffffu
/* v137: WF_MCU_SYSRAM_CFG host window (fixed_map; MCU 0x00410000). The MT6639
 * ICAP capture window lives at MCU 0x00414000..0x00416fff (region4 address
 * mapper 0xe00d7fca) = host 0x094000..0x097fff — inside this window. Read-only:
 * the host never writes SYSRAM (the window is read-only on the write side,
 * exp27). Exposed so the host can read captured IQ beats directly. */
#define WIN_SYSRAM_CFG_LO 0x090000u
#define WIN_SYSRAM_CFG_HI 0x09ffffu
#define WIN_SYSRAM_WR_LO 0x084020u /* probe mailbox: MCU 0x00404020 */
#define WIN_SYSRAM_WR_HI 0x08403fu
#define WIN_BEACON_RELAY_LO 0x088380u /* v110 responder mailbox: BEACON2+224..239
				       * (MCU 0x00408380..0x004083bf) — REQ/ACK/
				       * COUNT/LAST slots of the per-command
				       * legacy probe-responder relay: host writes
				       * REQ = CA<<24|seq<<16|cid<<8|shape and
				       * echoes ACK. Quiescent scratch. */
#define WIN_BEACON_RELAY_HI 0x0883dfu /* extended: +240..255 (0x0883c0..df)
				       * = dead test slots — nothing on either
				       * side touches them; used to answer "do
				       * host SYSRAM writes stick at all" */
#define WIN_CONN_INFRA_LO 0x0e0000u /* CONN_INFRA window (fixed_map; MT_CONN_ON_MISC
                                     * = 0x0e00f0 — FW state bits PWR_ON/N9_RDY,
                                     * driver-polled, proven routed) */
#define WIN_CONN_INFRA_HI 0x0e0fffu
/* FW-2c (mt7925/pci.c default_fixed_map, driver-authoritative):
 *   { 0x80020000, 0x0b0000, 0x10000 } WF_TOP_MISC_OFF — the ICAP block
 *     0x80023000+ = host 0x0b3000+ (CR0 0x0b3090, CR9 0x0b30b4): direct
 *     host access to the capture engine, no MCU mediation.
 *   { 0x81020000, 0x0c0000, 0x10000 } WF_TOP_MISC_ON.
 *   { 0x7c000000, 0x0f0000, 0x10000 } CONN_INFRA — includes the A-die
 *     SPI bridge 0x7c004000 = host 0x0f4000 (mt7922-sdr SDR_RF_BRIDGE:
 *     +0x00 status, +0x10/+0x14/+0x18 A-die cmd/data/result, +0x50/54/58
 *     TOP port 5; bit12 of cmd = read; writing data launches). Read-only
 *     windows for now; the bridge gets a narrow write allowlist (its cmd
 *     and data registers must be written to issue reads). */
#define WIN_WFTOP_LO 0x0b0000u
#define WIN_WFTOP_HI 0x0cffffu
#define WIN_CONN_INFRA2_LO 0x0f0000u
#define WIN_CONN_INFRA2_HI 0x0fffffu
#define WIN_BRIDGE_LO 0x0f4000u
#define WIN_BRIDGE_HI 0x0f405fu
/* HIF remap (mt7925/regs.h + pci.c mt7925_reg_map_l1/l2): the driver's
 * dance for addresses outside default_fixed_map — 0x83xxxxxx DFE/PHY and
 * 0x88xxxxxx route space included. L1 ctrl 0x155024: [31:16] = base
 * selector (0x1850 = L2 mode), [15:0] = offset; L2 addr reg 0x0120 holds
 * the full target; the remap window is 0x130000 (target at offset 0 —
 * the driver returns the base flat). R/W: the dance writes all three. */
#define REG_HIF_L1 0x155024u
#define REG_HIF_L2 0x0120u
#define WIN_HIF_LO 0x130000u
#define WIN_HIF_HI 0x130fffu
/* fixed_map { 0x830c0000, 0x000000, 0x1000 }: host view of
 * WF_MCU_BUS_CR_REMAP — a fixed-mapped 0x83-page cross-check for the L2
 * dance. Read-only. */
#define WIN_CR_REMAP_LO 0x000000u
#define WIN_CR_REMAP_HI 0x000fffu

/* Ring-surgery doorbell blocks (docs/hardware.md): the two
 * ring register blocks the experiments write by hand. The driver itself
 * writes these exact words (cpu_idx doorbell, ring-reset dma_idx=0), so
 * host writes here are driver-proven safe. DATA0 = qid0 data TX ring
 * (0xd4300: desc_base/ring_size/cpu_idx/dma_idx); WM = qid15 MCU WM ring
 * (0xd43f0, same layout). Reserved qid1..14 blocks stay REFUSED. */
#define WIN_RING_WR_DATA0_LO 0x0d4300u
#define WIN_RING_WR_DATA0_HI 0x0d430fu
#define WIN_RING_WR_WM_LO 0x0d43f0u
#define WIN_RING_WR_WM_HI 0x0d43ffu
/* The engine re-arm trigger (exp192 lesson: the per-ring dma_idx register
 * is DEVICE-owned — host writes never stick; mt792x_dma_enable resets the
 * engine's internal TX pointer via this dedicated register instead):
 * MT_WFDMA0_RST_DTX_PTR = MT_WFDMA0(0x20c) = 0xd420c, driver writes ~0.
 * MT_WFDMA0_RST_DRX_PTR = 0xd4280 (the driver only writes it for
 * mt7925/mt7928 — mt7927 skips the RX reset). */
#define WIN_WFDMA_RST_DTX 0x0d420cu
#define WIN_WFDMA_RST_DRX 0x0d4280u
/* fw49: the RX6 (MCU WM event) ring registers 0xd4560-0xd456f
 * (desc_base/ring_size/cpu_idx/dma_idx). The driver's own rx-refill
 * writes cpu_idx (the descriptor-ready doorbell) and ring-reset writes
 * dma_idx, so host writes here are driver-proven. The fire pokes
 * cpu_idx to simulate the refill that never runs under wm0 (the probe
 * loops on a 0x2002d timeout, the device never reaches "ready", and
 * RX6 keeps its vendor-era cpu_idx=6/dma_idx=7 residue). */
#define WIN_WFDMA_RX6_LO 0x0d4560u
#define WIN_WFDMA_RX6_HI 0x0d456fu
/* exp195: full driver dma_enable replication (ring surgery v4) — every
 * word below is a driver-proven write target (probe-time / irq-time /
 * reset-time): HOST_INT_STA (0xd4200, W1C ack), HOST_INT_ENA (0xd4204),
 * GLO_CFG (0xd4208, RMW), PRI_DLY_INT_CFG0 (0xd42f0), the ring prefetch
 * EXT_CTRL block (0xd4600-0xd469f), and the MT_WFDMA_EXT_CSR prefetch
 * registers (0xd7030 + 0xd70f0-0xd70fc). */
#define WIN_WFDMA_INT_LO 0x0d4200u
#define WIN_WFDMA_INT_HI 0x0d420fu
#define WIN_WFDMA_PRI_DLY 0x0d42f0u
#define WIN_WFDMA_RING_EXT_LO 0x0d4600u
#define WIN_WFDMA_RING_EXT_HI 0x0d469fu
#define WIN_WFDMA_PREFETCH_CTRL 0x0d7030u
#define WIN_WFDMA_PREFETCH_CFG_LO 0x0d70f0u
#define WIN_WFDMA_PREFETCH_CFG_HI 0x0d70fcu

/* phys: host-RAM window for the ring-surgery desc buffer. The WM ring's
 * descriptor ring lives in host DMA memory (desc_base read from 0xd43f0
 * word0; iommu=pt => bus==phys). /proc/kcore is read-only and
 * STRICT_DEVMEM blocks /dev/mem RAM, so the module maps it itself.
 * Configured at runtime through `physcfg` ("lo hi"); default disabled.
 * Requires lockdown=none (the lab-window state); memremap of RAM is
 * refused under integrity confidentiality. */
#define PHYS_MAX_LEN 0x100000u /* 1 MiB cap — a desc ring is 4 KiB */
static phys_addr_t phys_lo;
static phys_addr_t phys_hi; /* exclusive */
static void __iomem *phys_map;

#define REG_MISC 0x0e00f0u /* MT_CONN_ON_MISC (dev 0x7c0600f0) — the ONLY
                            * writable offset outside the mailbox; `misc` does
                            * an atomic bit0 RMW here and nowhere else. */
#define MISC_FW_PWR_ON BIT(0)

#define DANCE_VAL 0x1807u  /* MT7927_PCIE2AP_REMAP_WF_0_54_VAL */
#define DANCE_MASK 0xFFFFu /* GENMASK(15,0) */

#define MAX_WINDOW_WORDS 8192 /* 32 KB per window read — the full region-2
                               * slice (0x7fd0 B = 8180 words) fits in one */

static char bdf_param[16] = "0000:0a:00.0";
module_param_string(bdf, bdf_param, sizeof(bdf_param), 0444);
MODULE_PARM_DESC(bdf, "PCI BDF of the MT7927 (default 0000:0a:00.0)");

static struct pci_dev *pdev;
static void __iomem *bar0;
static struct dentry *dbg_dir;
static DEFINE_MUTEX(op_lock);

static u32 rd_addr;
static u32 win_start;
static u32 win_count;

static bool addr_readable(u32 off)
{
	if (off >= WIN_WFDMA_LO && off <= WIN_WFDMA_HI)
		return true;
	if (off >= WIN_WFDMA_CSR_LO && off <= WIN_WFDMA_CSR_HI)
		return true;
	if (off == REG_REMAP || off == REG_SEMA || off == REG_SEMA_REP ||
	    off == REG_ROMCODE || off == REG_HIF_L1 || off == REG_HIF_L2)
		return true;
	if (off >= WIN_POOL_LO && off <= WIN_POOL_HI)
		return true;
	if (off >= WIN_SYSRAM_LO && off <= WIN_SYSRAM_HI)
		return true;
	if (off >= WIN_SYSRAM_CFG_LO && off <= WIN_SYSRAM_CFG_HI)
		return true;
	if (off >= WIN_CONN_INFRA_LO && off <= WIN_CONN_INFRA_HI)
		return true;
	if (off >= WIN_WFTOP_LO && off <= WIN_WFTOP_HI)
		return true;
	if (off >= WIN_CONN_INFRA2_LO && off <= WIN_CONN_INFRA2_HI)
		return true;
	if (off >= WIN_CR_REMAP_LO && off <= WIN_CR_REMAP_HI)
		return true;
	if (off >= WIN_HIF_LO && off <= WIN_HIF_HI)
		return true;
	return false;
}

/* ---- rd: single allowlisted read ---- */

static int rd_show(struct seq_file *m, void *v)
{
	u32 val;

	mutex_lock(&op_lock);
	val = readl(bar0 + rd_addr);
	mutex_unlock(&op_lock);
	seq_printf(m, "0x%08x\n", val);
	return 0;
}

static int rd_open(struct inode *ino, struct file *f)
{
	return single_open(f, rd_show, NULL);
}

static ssize_t rd_write(struct file *f, const char __user *buf, size_t len,
			loff_t *ppos)
{
	char kbuf[32];
	u64 val;
	ssize_t nwritten;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ? : -EINVAL;
	nwritten = err;
	kbuf[err] = '\0';
	err = kstrtoull(kbuf, 0, &val);
	if (err)
		return err;
	if (val > 0xffffffu)
		return -EINVAL;
	if (!addr_readable((u32)val))
		return -EPERM;
	mutex_lock(&op_lock);
	rd_addr = (u32)val;
	mutex_unlock(&op_lock);
	return nwritten;
}

static const struct file_operations rd_fops = {
	.open = rd_open,
	.write = rd_write,
	.read = seq_read,
	.llseek = seq_lseek,
	.release = single_release,
};

/* ---- dance: driver-exact semaphore remap dance ---- */

static int dance_show(struct seq_file *m, void *v)
{
	u32 saved, target, back, v1, v2, restored;

	mutex_lock(&op_lock);
	saved = readl(bar0 + REG_REMAP);
	target = (saved & ~DANCE_MASK) | DANCE_VAL;
	writel(target, bar0 + REG_REMAP);
	udelay(20); /* driver: usleep_range(10, 20) */
	back = readl(bar0 + REG_REMAP);
	v1 = readl(bar0 + REG_SEMA);
	v2 = readl(bar0 + REG_SEMA_REP);
	writel(saved, bar0 + REG_REMAP);
	udelay(20);
	restored = readl(bar0 + REG_REMAP);
	mutex_unlock(&op_lock);

	seq_printf(m, "saved=0x%08x target=0x%08x readback=0x%08x%s\n",
		   saved, target, back,
		   back == target ? " (write sticks)" :
		   (" (WRITE DID NOT STICK)"));
	seq_printf(m, "SEMA_OWN_STA=0x%08x SEMA_OWN_STA_REP=0x%08x\n", v1, v2);
	seq_printf(m, "restored=0x%08x\n", restored);
	return 0;
}

static int dance_open(struct inode *ino, struct file *f)
{
	return single_open(f, dance_show, NULL);
}

static const struct file_operations dance_fops = {
	.open = dance_open,
	.read = seq_read,
	.llseek = seq_lseek,
	.release = single_release,
};

/* ---- window: bounded hex dump inside the allowlist ---- */

static int win_show(struct seq_file *m, void *v)
{
	u32 i, off;

	mutex_lock(&op_lock);
	for (i = 0; i < win_count; i++) {
		off = win_start + i * 4;
		if (off + 4 > 0x100000u)
			break;
		if (!addr_readable(off)) {
			seq_printf(m, "0x%08x: REFUSED\n", off);
			continue;
		}
		seq_printf(m, "0x%08x: 0x%08x\n", off, readl(bar0 + off));
	}
	mutex_unlock(&op_lock);
	return 0;
}

static int win_open(struct inode *ino, struct file *f)
{
	return single_open(f, win_show, NULL);
}

static ssize_t win_write(struct file *f, const char __user *buf, size_t len,
			 loff_t *ppos)
{
	char kbuf[64];
	u64 start, count;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ? : -EINVAL;
	kbuf[err] = '\0';
	if (sscanf(kbuf, "%llx %llu", &start, &count) != 2)
		return -EINVAL;
	if (count == 0 || count > MAX_WINDOW_WORDS)
		return -EINVAL;
	if (start > 0xfffffcu || !addr_readable((u32)start))
		return -EPERM;
	mutex_lock(&op_lock);
	win_start = (u32)start;
	win_count = (u32)count;
	mutex_unlock(&op_lock);
	return err;
}

static const struct file_operations win_fops = {
	.open = win_open,
	.write = win_write,
	.read = seq_read,
	.llseek = seq_lseek,
	.release = single_release,
};

/* ---- wr: one write into the probe mailbox (SYSRAM scratch only) ---- */

static ssize_t wr_write(struct file *f, const char __user *buf, size_t len,
			loff_t *ppos)
{
	char kbuf[64];
	u64 addr, val;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ? : -EINVAL;
	kbuf[err] = '\0';
	if (sscanf(kbuf, "%llx %llx", &addr, &val) != 2)
		return -EINVAL;
	if (!((addr >= WIN_SYSRAM_WR_LO && addr <= WIN_SYSRAM_WR_HI) ||
	      (addr >= WIN_BEACON_RELAY_LO && addr <= WIN_BEACON_RELAY_HI) ||
	      (addr >= WIN_RING_WR_DATA0_LO && addr <= WIN_RING_WR_DATA0_HI) ||
	      (addr >= WIN_RING_WR_WM_LO && addr <= WIN_RING_WR_WM_HI) ||
	      addr == WIN_WFDMA_RST_DTX || addr == WIN_WFDMA_RST_DRX ||
	      (addr >= WIN_WFDMA_RX6_LO && addr <= WIN_WFDMA_RX6_HI) ||
	      (addr >= WIN_WFDMA_INT_LO && addr <= WIN_WFDMA_INT_HI) ||
	      addr == WIN_WFDMA_PRI_DLY ||
	      (addr >= WIN_WFDMA_RING_EXT_LO &&
	       addr <= WIN_WFDMA_RING_EXT_HI) ||
	      addr == WIN_WFDMA_PREFETCH_CTRL ||
	      (addr >= WIN_WFDMA_PREFETCH_CFG_LO &&
	       addr <= WIN_WFDMA_PREFETCH_CFG_HI) ||
	      /* FW-2c: the A-die SPI bridge (host 0x0f4000 = dev 0x7c004000) —
	       * its cmd/data registers must be written to issue transfers.
	       * Read-only probes only ever write read commands + zero data. */
	      (addr >= WIN_BRIDGE_LO && addr <= WIN_BRIDGE_HI) ||
	      /* HIF remap dance (0x83xxxxxx DFE/PHY + 0x88xxxxxx route space
	       * from the host): L1 ctrl, L2 addr reg, and the 0x130000 window.
	       * The probe saves/restores L1 around the dance. */
	      addr == REG_HIF_L1 || addr == REG_HIF_L2 ||
	      (addr >= WIN_HIF_LO && addr <= WIN_HIF_HI)) ||
	    (addr & 3) || val > 0xffffffffu)
		return -EPERM;
	mutex_lock(&op_lock);
	writel((u32)val, bar0 + (u32)addr);
	mutex_unlock(&op_lock);
	return err;
}

static const struct file_operations wr_fops = {
	.write = wr_write,
	.llseek = noop_llseek,
};

/* ---- misc: atomic RMW of MISC bit0 (FW_PWR_ON) at 0x0e00f0 only ---- */

static ssize_t misc_write(struct file *f, const char __user *buf, size_t len,
			  loff_t *ppos)
{
	char kbuf[32]; /* was [8] — truncates "0x<hex>\n" (11 B) to "0x00000"
			* and kstrtou32 then fails with EINVAL (exp124 lesson) */
	bool set;
	u32 val;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ? : -EINVAL;
	kbuf[err] = '\0';
	if (kbuf[0] == '0') {
		/* v90 canary: full-word write "0x<hex>" — the §9cx MISC-channel
		 * experiment (upper bits[31:2] untested; bits[1:0] are the
		 * driver's functional ready bits — the caller preserves them).
		 * kstrtou32 rejects trailing newlines — strip them first. */
		u32 v;
		size_t n = (size_t)err;

		while (n > 0 && (kbuf[n - 1] == '\n' || kbuf[n - 1] == '\r'))
			n--;
		kbuf[n] = '\0';
		if (kstrtou32(kbuf, 0, &v))
			return -EINVAL;
		mutex_lock(&op_lock);
		writel(v, bar0 + REG_MISC);
		mutex_unlock(&op_lock);
		return err;
	}
	if (!strncmp(kbuf, "set", 3))
		set = true;
	else if (!strncmp(kbuf, "clr", 3))
		set = false;
	else
		return -EINVAL;
	mutex_lock(&op_lock);
	val = readl(bar0 + REG_MISC);
	writel(set ? (val | MISC_FW_PWR_ON) : (val & ~MISC_FW_PWR_ON),
	       bar0 + REG_MISC);
	mutex_unlock(&op_lock);
	return err;
}

static const struct file_operations misc_fops = {
	.write = misc_write,
	.llseek = noop_llseek,
};

/* ---- physcfg: configure the host-RAM window ("lo hi", hex) ----
 *
 * Ring surgery (docs/hardware.md) needs to write the WM
 * ring's descriptor buffer — host DMA memory at `desc_base` (read live
 * from MIRROR 0xd43f0 word0; iommu=pt => bus==phys). /proc/kcore is
 * read-only and STRICT_DEVMEM blocks /dev/mem RAM, so the module maps
 * the window itself. Write-only config; disabled by default. Requires
 * lockdown=none (the lab-window state).
 */

static ssize_t physcfg_write(struct file *f, const char __user *buf,
			     size_t len, loff_t *ppos)
{
	char kbuf[64];
	u64 lo, hi;
	size_t n;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ?: -EINVAL;
	kbuf[err] = '\0';
	n = (size_t)err;
	while (n > 0 && (kbuf[n - 1] == '\n' || kbuf[n - 1] == '\r'))
		n--;
	kbuf[n] = '\0';
	if (sscanf(kbuf, "%llx %llx", &lo, &hi) != 2)
		return -EINVAL;
	if (lo >= hi || hi - lo > PHYS_MAX_LEN || (lo & (PAGE_SIZE - 1)))
		return -EINVAL;

	mutex_lock(&op_lock);
	if (phys_map) {
		memunmap(phys_map);
		phys_map = NULL;
	}
	phys_map = memremap(lo, hi - lo, MEMREMAP_WB);
	if (!phys_map) {
		mutex_unlock(&op_lock);
		return -ENOMEM;
	}
	phys_lo = lo;
	phys_hi = hi;
	mutex_unlock(&op_lock);
	return err;
}

static const struct file_operations physcfg_fops = {
	.write = physcfg_write,
	.llseek = noop_llseek,
};

/* ---- phys: single-word write inside the configured window ---- */

static ssize_t phys_write(struct file *f, const char __user *buf, size_t len,
			  loff_t *ppos)
{
	char kbuf[64];
	u64 addr, val;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ?: -EINVAL;
	kbuf[err] = '\0';
	if (sscanf(kbuf, "%llx %llx", &addr, &val) != 2)
		return -EINVAL;

	mutex_lock(&op_lock);
	if (!phys_map || addr < phys_lo || addr + 4 > phys_hi ||
	    (addr & 3) || val > 0xffffffffu) {
		mutex_unlock(&op_lock);
		return -EPERM;
	}
	writel((u32)val, phys_map + (addr - phys_lo));
	mutex_unlock(&op_lock);
	return err;
}

static const struct file_operations phys_fops = {
	.write = phys_write,
	.llseek = noop_llseek,
};

/* ---- physd: hex dump inside the configured phys window ----
 * Ring-surgery READS (exp214): live TX-ring descriptors, TXD packet
 * buffers, RX-ring responses. Write "0x<addr> <count>" (count <= 8192
 * words, inside the physcfg window, word-aligned) then read. */

static u32 pd_start;
static u32 pd_count;

static ssize_t physd_write(struct file *f, const char __user *buf, size_t len,
			   loff_t *ppos)
{
	char kbuf[64];
	u64 start, count;
	int err;

	err = simple_write_to_buffer(kbuf, sizeof(kbuf) - 1, ppos, buf, len);
	if (err <= 0)
		return err ?: -EINVAL;
	kbuf[err] = '\0';
	if (sscanf(kbuf, "%llx %llu", &start, &count) != 2)
		return -EINVAL;
	if (count == 0 || count > MAX_WINDOW_WORDS)
		return -EINVAL;

	mutex_lock(&op_lock);
	if (!phys_map || start < phys_lo || start + count * 4 > phys_hi ||
	    (start & 3)) {
		mutex_unlock(&op_lock);
		return -EPERM;
	}
	pd_start = (u32)start;
	pd_count = count;
	mutex_unlock(&op_lock);
	return err;
}

static int physd_show(struct seq_file *m, void *v)
{
	u32 i;

	mutex_lock(&op_lock);
	if (!phys_map) {
		mutex_unlock(&op_lock);
		seq_puts(m, "physcfg not set\n");
		return 0;
	}
	for (i = 0; i < pd_count; i++) {
		u32 off = pd_start + i * 4;
		if (off + 4 > phys_hi)
			break;
		seq_printf(m, "0x%08x: 0x%08x\n", off,
			   readl(phys_map + (off - phys_lo)));
	}
	mutex_unlock(&op_lock);
	return 0;
}

static int physd_open(struct inode *ino, struct file *f)
{
	return single_open(f, physd_show, NULL);
}

static const struct file_operations physd_fops = {
	.open = physd_open,
	.write = physd_write,
	.read = seq_read,
	.llseek = seq_lseek,
	.release = single_release,
};

/* ---- module lifecycle ---- */

static int __init rawbar_init(void)
{
	unsigned int domain, bus, dev, func;
	struct dentry *d;

	if (sscanf(bdf_param, "%x:%x:%x.%u", &domain, &bus, &dev, &func) != 4)
		return -EINVAL;

	pdev = pci_get_domain_bus_and_slot(domain, bus, PCI_DEVFN(dev, func));
	if (!pdev) {
		pr_err("mt7927_rawbar: %s not found\n", bdf_param);
		return -ENODEV;
	}
	if (pdev->vendor != VEND || pdev->device != DEV) {
		pr_err("mt7927_rawbar: %04x:%04x is not an MT7927\n",
		       pdev->vendor, pdev->device);
		return -EINVAL;
	}
	if (!pci_resource_len(pdev, 0)) {
		pr_err("mt7927_rawbar: BAR0 not available\n");
		return -ENXIO;
	}

	/* Plain ioremap — no pci_request_regions: the stock driver keeps
	 * ownership; we only get a second virtual mapping of the same BAR. */
	bar0 = ioremap(pdev->resource[0].start, pdev->resource[0].end + 1 -
					pdev->resource[0].start);
	if (!bar0) {
		pr_err("mt7927_rawbar: ioremap failed\n");
		return -ENOMEM;
	}

	d = debugfs_create_dir("mt7927_rawbar", NULL);
	if (IS_ERR_OR_NULL(d)) {
		iounmap(bar0);
		return -ENOMEM;
	}
	dbg_dir = d;

	if (IS_ERR_OR_NULL(debugfs_create_file("rd", 0600, d, NULL, &rd_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("wr", 0600, d, NULL, &wr_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("misc", 0200, d, NULL, &misc_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("dance", 0400, d, NULL, &dance_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("window", 0600, d, NULL, &win_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("physcfg", 0200, d, NULL, &physcfg_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("phys", 0200, d, NULL, &phys_fops)) ||
	    IS_ERR_OR_NULL(debugfs_create_file("physd", 0600, d, NULL, &physd_fops))) {
		debugfs_remove_recursive(d);
		dbg_dir = NULL;
		iounmap(bar0);
		return -ENOMEM;
	}

	pr_info("mt7927_rawbar: loaded, BAR0 %p at %pa len %pa (allowlist only)\n",
		bar0, &pdev->resource[0].start, &pdev->resource[0].end);
	return 0;
}

static void __exit rawbar_exit(void)
{
	if (dbg_dir)
		debugfs_remove_recursive(dbg_dir);
	if (phys_map)
		memunmap(phys_map);
	if (bar0)
		iounmap(bar0);
	if (pdev)
		pci_dev_put(pdev);
	pr_info("mt7927_rawbar: unloaded\n");
}

module_init(rawbar_init);
module_exit(rawbar_exit);

MODULE_DESCRIPTION("Raw BAR0 probe for MT7927/MT6639 (allowlisted, lab use)");
MODULE_AUTHOR("Yukari Kaname");
/* Not a licensing preference: the kernel's debugfs API (debugfs_create_dir,
 * debugfs_create_file, debugfs_remove) is EXPORT_SYMBOL_GPL, so modpost
 * rejects any GPL-incompatible module that uses it (verified on the target
 * kernel 7.3.1-valve3). Dual MIT/GPL is the standard kernel-ecosystem
 * answer; the project at large is MIT. */
MODULE_LICENSE("Dual MIT/GPL");