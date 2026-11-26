#!/usr/bin/env python3
"""The packages' scripts and rules: their syntax, and their recovery transitions on temporary filesystems,
without root, mounts or services."""
import contextlib
import fcntl
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import sys
import re
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import unittest
import gzip
import tarfile
import zipfile
import zlib

sys.dont_write_bytecode = True
REPO = Path(__file__).resolve().parents[2]
BOOTIMG = REPO / 'packages/thor-system/root/usr/lib/thor/bootimg.py'
spec = importlib.util.spec_from_file_location('bootimg', BOOTIMG)
bootimg = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bootimg)


class Machine:
    def __init__(self):
        self.temp = tempfile.TemporaryDirectory(prefix='thor-package-test-')
        self.root = Path(self.temp.name)
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        self.env = {**os.environ, 'PATH': f'{self.bin}:/usr/bin:/bin'}

    def file(self, name, text=''):
        path = self.root / name.lstrip('/')
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def command(self, name, body=':'):
        path = self.file(f'bin/{name}', f'#!/bin/sh\n{body}\n')
        path.chmod(0o755)

    def run(self, source, roots, **env):
        source = re.sub('|'.join(re.escape(prefix) for prefix in roots), lambda match: f'{self.root}{match.group()}', source)
        script = self.file('script', source)
        return subprocess.run(['bash', script], env={**self.env, **env}, capture_output=True, text=True, timeout=15)

    def close(self):
        self.temp.cleanup()


def tracked(*paths):
    out = subprocess.run(['git', '-C', REPO, 'ls-files', '-z', *paths], capture_output=True, text=True, check=True).stdout
    return [REPO / name for name in out.split('\0') if name]


def shebang(path):
    with open(path, 'rb') as f:
        first = f.readline(200)
    return first.decode(errors='replace').strip() if first.startswith(b'#!') else ''


# Syntax only bash has, in a script for /bin/sh (dash, busybox's ash and Android's mksh lack it): [[ ]],
# process substitution, arrays, PIPESTATUS, $'...' strings, &>.
BASHISMS = re.compile(r"(^|[\s;&|(])\[\[\s|[<>]\(|^\s*function\s|\bPIPESTATUS\b|\$\{\w+\[|^\s*\w+=\(|\$'|&>")


class Syntax(unittest.TestCase):
    """Every shell script, PKGBUILD and install file of the packages and tools parses, and one for /bin/sh
    has no bash-only syntax; the Python scripts compile; makepkg reads every PKGBUILD; the udev and polkit
    rules parse. (makepkg, udevadm and node: each part skipped, said, where the tool is missing.)"""

    def shell(self):
        scripts = []
        for path in tracked('packages', 'tools', 'clamshell/android'):
            line = shebang(path)
            if path.name == 'PKGBUILD' or path.suffix == '.install' or line.endswith('bash'):
                scripts.append((path, 'bash'))
            elif line.endswith('sh') or (path.suffix == '.sh' and not line):
                scripts.append((path, 'sh'))
        return scripts

    def test_shell_scripts_parse_and_those_for_sh_use_only_sh(self):
        scripts = self.shell()
        self.assertGreater(len(scripts), 40)
        for path, shell in scripts:
            with self.subTest(path=str(path.relative_to(REPO))):
                result = subprocess.run(['bash', '-n', path], capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                if shell == 'sh':
                    lines = [f'{n}: {line}' for n, line in enumerate(path.read_text().splitlines(), 1)
                             if not line.lstrip().startswith('#') and BASHISMS.search(line)]
                    self.assertEqual(lines, [], 'bash-only syntax in a script for sh')

    def test_python_scripts_compile(self):
        for path in tracked('packages', 'tools', 'clamshell/android'):
            if path.suffix == '.py' or 'python' in shebang(path):
                with self.subTest(path=str(path.relative_to(REPO))):
                    compile(path.read_text(), str(path), 'exec')

    @unittest.skipUnless(shutil.which('makepkg'), 'no makepkg here')
    def test_makepkg_reads_every_pkgbuild(self):
        for path in tracked('packages'):
            if path.name == 'PKGBUILD':
                with self.subTest(package=path.parent.name):
                    result = subprocess.run(['makepkg', '--printsrcinfo'], cwd=path.parent, capture_output=True, text=True, timeout=30)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn('pkgname = ', result.stdout)

    @unittest.skipUnless(shutil.which('udevadm') and subprocess.run(['udevadm', 'verify', '--help'], capture_output=True).returncode == 0,
                         'no udevadm verify here')
    def test_udev_rules_parse(self):
        rules = [path for path in tracked('packages') if path.parent.name == 'rules.d' and 'udev' in path.parts]
        self.assertGreater(len(rules), 0)
        result = subprocess.run(['udevadm', 'verify', '--no-style', *rules], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    @unittest.skipUnless(shutil.which('node'), 'no node here')
    def test_polkit_rules_parse(self):
        rules = [path for path in tracked('packages') if 'polkit-1' in path.parts]
        self.assertGreater(len(rules), 0)
        for path in rules:
            with self.subTest(path=str(path.relative_to(REPO))):
                result = subprocess.run(['node', '--check'], input=path.read_text(), capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)


class Packaging(unittest.TestCase):
    def test_every_file_a_package_installs_in_etc_is_backup(self):
        """A file in /etc invites edits: pacman keeps an edited one only if it is in backup=."""
        for root in sorted((REPO / 'packages').glob('*/root')):
            with self.subTest(package=root.parent.name):
                etc = sorted(str(path.relative_to(root)) for path in (root / 'etc').rglob('*') if path.is_file())
                out = subprocess.run(['bash', '-c', 'source PKGBUILD; printf "%s\\n" "${backup[@]}"'], cwd=root.parent,
                                     capture_output=True, text=True, check=True).stdout
                self.assertEqual(etc, sorted(line for line in out.splitlines() if line))


    def test_the_keyring_is_installed_after_pacman(self):
        """Its install script runs pacman-key: in one transaction (an image's), pacman must come first."""
        out = subprocess.run(['bash', '-c', 'source PKGBUILD; printf "%s\\n" "${depends[@]}"'], cwd=REPO / 'packages/thor-keyring',
                             capture_output=True, text=True, check=True).stdout
        self.assertIn('pacman', out.split())

    @unittest.skipUnless(shutil.which('visudo'), 'no visudo here')
    def test_the_sudoers_file_parses(self):
        result = subprocess.run(['visudo', '-c', '-f', REPO / 'packages/thor-system/root/etc/sudoers.d/10-thor-wheel'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    @unittest.skipUnless(shutil.which('makepkg') and shutil.which('fakeroot') and shutil.which('bsdtar'), 'no makepkg here')
    def test_thor_system_installs_sudoers_with_sudos_modes(self):
        m = Machine()
        self.addCleanup(m.close)
        shutil.copytree(REPO / 'packages/thor-system', m.root / 'thor-system', symlinks=True)
        conf = m.file('makepkg.conf', "CARCH=x86_64\nBUILDENV=(!sign)\nOPTIONS=(!strip !debug emptydirs)\nPKGEXT='.pkg.tar'\nSRCEXT='.src.tar.gz'\n")
        env = {**m.env, 'THOR_REPO': str(REPO), 'PKGDEST': str(m.root), 'BUILDDIR': str(m.root / 'build')}
        result = subprocess.run(['makepkg', '-f', '--nodeps', '--noconfirm', '--config', conf], cwd=m.root / 'thor-system', env=env,
                                capture_output=True, text=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout[-2000:] + result.stderr[-2000:])
        package = next(m.root.glob('thor-system-*.pkg.tar'))
        listing = subprocess.run(['bsdtar', '-tvf', package], capture_output=True, text=True, check=True).stdout
        modes = {line.split()[-1]: line.split()[0] for line in listing.splitlines()}
        self.assertEqual((modes['etc/sudoers.d/'], modes['etc/sudoers.d/10-thor-wheel']), ('drwxr-x---', '-r--r-----'))


QUIET = 'quiet loglevel=3 rd.udev.log_level=3 vt.global_cursor_default=0 systemd.show_status=error logo.nologo'


class BootRecovery(unittest.TestCase):
    def machine(self):
        m = Machine()
        self.addCleanup(m.close)
        esp = m.root / 'run/thor-esp'
        m.file('run/thor-esp/loader/entries/thor.conf', 'title Thor\nlinux /thor-a/Image\ninitrd /thor-a/initramfs.img\ndevicetree /thor-a/thor.dtb\noptions root=LABEL=THOR_ROOT rw\n')
        for name in ['Image', 'initramfs.img', 'thor.dtb']:
            m.file(f'run/thor-esp/thor-a/{name}', f'old {name}')
        m.file('run/thor-esp/thor-a/release', 'old\n')
        m.file('run/thor-esp/EFI/BOOT/BOOTAA64.EFI', 'old EFI')
        m.file('usr/lib/modules/new/Image', 'new Image')
        m.file('usr/lib/modules/new/dtbs/qcs8550-ayn-thor.dtb', 'new thor.dtb')
        m.file('usr/lib/systemd/boot/efi/systemd-bootaa64.efi', 'new EFI')
        m.file('usr/lib/thor/bootimg.py', BOOTIMG.read_text())
        helper = m.file('usr/lib/thor/thor-modules', '#!/bin/sh\nexit 0\n')
        helper.chmod(0o755)
        m.file('var/log/.keep')
        m.file('boot/.keep')
        bootimg.write({
            'kernel': gzip.compress(b'old Image') + b'old thor.dtb',
            'ramdisk': b'old initramfs.img', 'second': b'',
            'kernel_addr': 0, 'ramdisk_addr': 0, 'second_addr': 0, 'tags_addr': 0,
            'page': 4096, 'os_version': 0, 'name': b'Thor', 'cmdline': 'root=LABEL=THOR_ROOT rw',
        }, esp / 'KERNEL')
        m.command('pacman', f'echo {m.root}/usr/lib/modules/new/Image')
        m.command('findmnt', 'echo /dev/mmcblk0p2')
        m.command('lsblk', f'''case "$*" in
    *PARTTYPE*) printf '/dev/mmcblk0p1 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\\n/dev/mmcblk0p2 0fc63daf-8483-4772-8e79-3d69d8477de4\\n' ;;
    *PARTUUID*) echo 1234-02 ;;
    *) echo mmcblk0 ;;
esac''')
        m.file('etc/fstab', '# root is on the command line\n')
        m.command('filefrag', "echo '0: 0.. 0: 123..'")
        m.command('mountpoint', 'exit 0')
        m.command('mount', f'echo "$@" >> {m.root}/mounts')
        m.command('umount')
        m.command('sync', f'echo sync >> {m.root}/events')
        m.command('mkinitcpio', f"printf 'new initramfs.img' > {m.root}/boot/initramfs-thor.img")
        m.command('mv', f'''n=$(cat {m.root}/renames 2>/dev/null || echo 0)
n=$((n+1)); echo "$n" > {m.root}/renames
for last; do :; done; echo "mv ${{last#{m.root}/run/thor-esp/}}" >> {m.root}/events
[ "${{FAIL_BEFORE:-0}}" != "$n" ] || exit 73
/usr/bin/mv "$@" || exit
[ "${{FAIL_AFTER:-0}}" != "$n" ] || exit 74''')
        return m

    def run_boot(self, m, **env):
        source = (REPO / 'packages/thor-system/root/usr/bin/thor-boot').read_text()
        return m.run(source, ['/usr/lib/thor', '/usr/lib/modules/', '/boot/', '/var/log/', '/run/thor-esp', '/run/thor-boot.lock', '/usr/lib/systemd/boot/efi', '/var/lib/thor', '/etc/fstab'], **env)

    def entry(self, m, name):
        """An entry's fields, checked to name one complete slot of one generation."""
        esp = m.root / 'run/thor-esp'
        fields = dict(line.split(maxsplit=1) for line in (esp / 'loader/entries' / name).read_text().splitlines())
        image = (esp / fields['linux'].lstrip('/')).read_text()
        generation = image.split()[0]
        self.assertIn(generation, ['old', 'new'])
        self.assertEqual((esp / fields['initrd'].lstrip('/')).read_text(), f'{generation} initramfs.img')
        self.assertEqual((esp / fields['devicetree'].lstrip('/')).read_text(), f'{generation} thor.dtb')
        return fields

    def coherent(self, m):
        esp = m.root / 'run/thor-esp'
        fields = self.entry(m, 'thor.conf')
        # The previous kernel's entry, if there is one, names the other slot, complete.
        if (esp / 'loader/entries/thor-prev.conf').exists():
            self.assertNotEqual(self.entry(m, 'thor-prev.conf')['linux'], fields['linux'])
        abl = bootimg.read(esp / 'KERNEL')
        stream = zlib.decompressobj(16 + zlib.MAX_WBITS)
        kernel = stream.decompress(abl['kernel'])
        abl_generation = kernel.decode().split()[0]
        self.assertIn(abl_generation, ['old', 'new'])
        self.assertEqual(stream.unused_data, f'{abl_generation} thor.dtb'.encode())
        self.assertEqual(abl['ramdisk'], f'{abl_generation} initramfs.img'.encode())
        return fields['linux']

    def test_every_publication_failure_keeps_each_selected_boot_set_coherent(self):
        for when, code in [('FAIL_BEFORE', 73), ('FAIL_AFTER', 74)]:
            for step in range(1, 5):
                with self.subTest(when=when, step=step):
                    m = self.machine()
                    result = self.run_boot(m, **{when: str(step)})
                    self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                    self.coherent(m)
                    result = self.run_boot(m)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual((m.root / 'run/thor-esp' / self.coherent(m).lstrip('/')).read_text(), 'new Image')

    def test_the_files_the_entry_names_reach_the_card_before_its_rename(self):
        m = self.machine()
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        events = (m.root / 'events').read_text().splitlines()
        # (FAT orders no metadata writes: only a sync between them orders the renames.)
        self.assertEqual(events[:7], ['sync', 'mv thor-b', 'mv KERNEL', 'mv EFI/BOOT/BOOTAA64.EFI', 'sync', 'mv loader/entries/thor.conf', 'sync'])

    def test_the_slot_left_is_a_second_entry_and_its_kernel_is_kept(self):
        m = self.machine()
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.coherent(m), '/thor-b/Image')
        prev = self.entry(m, 'thor-prev.conf')
        self.assertEqual((prev['title'], prev['linux'], prev['options']), ('Thor, previous kernel', '/thor-a/Image', f'root=PARTUUID=1234-02 rw {QUIET}'))
        self.assertEqual((m.root / 'run/thor-esp/thor-a/Image').read_text(), 'old Image')
        self.assertEqual((m.root / 'var/lib/thor/boot-releases').read_text(), 'new\nold\n')
        # The next update fills the slot the previous entry named: that entry then names the other one.
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.coherent(m), '/thor-a/Image')
        self.assertEqual(self.entry(m, 'thor-prev.conf')['linux'], '/thor-b/Image')
        self.assertEqual((m.root / 'var/lib/thor/boot-releases').read_text(), 'new\nnew\n')

    def test_a_failed_update_leaves_no_entry_naming_the_slot_it_was_filling(self):
        for step in range(1, 5):
            with self.subTest(step=step):
                m = self.machine()
                self.assertEqual(self.run_boot(m).returncode, 0)
                (m.root / 'renames').unlink()
                result = self.run_boot(m, FAIL_BEFORE=str(step))
                self.assertEqual(result.returncode, 73, result.stdout + result.stderr)
                self.coherent(m)

    def test_a_slot_that_records_no_kernel_makes_no_previous_entry(self):
        m = self.machine()
        (m.root / 'run/thor-esp/thor-a/release').unlink()
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse((m.root / 'run/thor-esp/loader/entries/thor-prev.conf').exists())
        self.assertIn('records no kernel', result.stdout)
        self.assertEqual((m.root / 'var/lib/thor/boot-releases').read_text(), 'new\n')

    def test_several_options_lines_are_one_command_line(self):
        m = self.machine()
        entry = m.root / 'run/thor-esp/loader/entries/thor.conf'
        entry.write_text(entry.read_text() + 'options quiet loglevel=3\n')
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(bootimg.read(m.root / 'run/thor-esp/KERNEL')['cmdline'], f'root=PARTUUID=1234-02 rw {QUIET}')
        self.assertEqual([line for line in entry.read_text().splitlines() if line.startswith('options')], [f'options root=PARTUUID=1234-02 rw {QUIET}'])

    def test_the_quiet_boots_options_missing_from_the_entry_are_added_after_its_own(self):
        m = self.machine()
        entry = m.root / 'run/thor-esp/loader/entries/thor.conf'
        # (The entry's own options: one of the quiet boot's with another value, one already there, and one
        # with an ampersand and a backslash.)
        entry.write_text(entry.read_text().replace('options root=LABEL=THOR_ROOT rw', 'options root=LABEL=THOR_ROOT rw loglevel=7 a=x&y\\z quiet'))
        expected = 'root=PARTUUID=1234-02 rw loglevel=7 a=x&y\\z quiet rd.udev.log_level=3 vt.global_cursor_default=0 systemd.show_status=error logo.nologo'
        for run in range(2):
            with self.subTest(run=run):
                result = self.run_boot(m)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(self.entry(m, 'thor.conf')['options'], expected)
                self.assertEqual(bootimg.read(m.root / 'run/thor-esp/KERNEL')['cmdline'], expected)

    def test_the_root_and_resume_are_set_from_fstab_replacing_the_entrys(self):
        cases = [
            # (A btrfs root on internal storage: its subvolume and options, resume from the swap partition.)
            ('PARTUUID=1234-02 / btrfs subvol=@,noatime,compress=zstd:1 0 0\nPARTUUID=1234-03 none swap defaults 0 0\n',
             f'root=PARTUUID=1234-02 rootflags=subvol=@,noatime,compress=zstd:1 rw {QUIET} resume=PARTUUID=1234-03'),
            # (The SD card: no line for /, the swap file by the root's partition and its first block.)
            ('# root is on the command line\n/swapfile none swap defaults 0 0\n',
             f'root=PARTUUID=1234-02 rw {QUIET} resume=PARTUUID=1234-02 resume_offset=123'),
            # (No swap: no resume, the entry's old one gone.)
            ('# root is on the command line\n', f'root=PARTUUID=1234-02 rw {QUIET}'),
        ]
        for fstab, expected in cases:
            with self.subTest(fstab=fstab):
                m = self.machine()
                m.file('etc/fstab', fstab)
                entry = m.root / 'run/thor-esp/loader/entries/thor.conf'
                entry.write_text(entry.read_text().replace('options root=LABEL=THOR_ROOT rw', 'options root=LABEL=THOR_ROOT rw resume=LABEL=THOR_ROOT resume_offset=9 rootflags=x'))
                for run in range(2):
                    result = self.run_boot(m)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertEqual(self.entry(m, 'thor.conf')['options'], expected)
                    self.assertEqual(bootimg.read(m.root / 'run/thor-esp/KERNEL')['cmdline'], expected)

    def test_an_unreadable_resume_offset_leaves_the_boot_files_as_they_were(self):
        m = self.machine()
        m.file('etc/fstab', '/swapfile none swap defaults 0 0\n')
        m.command('filefrag', 'echo incomplete')
        before = (m.root / 'run/thor-esp/loader/entries/thor.conf').read_text()
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('could not read the resume offset', result.stdout)
        self.assertEqual((m.root / 'run/thor-esp/loader/entries/thor.conf').read_text(), before)
        self.assertEqual(self.coherent(m), '/thor-a/Image')

    def test_without_linux_thor_only_the_entrys_options_are_set(self):
        m = self.machine()
        m.command('pacman', 'exit 1')
        m.file('etc/fstab', '/swapfile none swap defaults 0 0\n')
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((m.root / 'run/thor-esp/loader/entries/thor.conf').read_text(),
                         'title Thor\nlinux /thor-a/Image\ninitrd /thor-a/initramfs.img\ndevicetree /thor-a/thor.dtb\n'
                         f'options root=PARTUUID=1234-02 rw {QUIET} resume=PARTUUID=1234-02 resume_offset=123\n')
        self.assertEqual(bootimg.read(m.root / 'run/thor-esp/KERNEL')['cmdline'], 'root=LABEL=THOR_ROOT rw')
        self.assertFalse((m.root / 'boot/initramfs-thor.img').exists())
        # (No loader entry, or no EFI system partition: nothing to do.)
        (m.root / 'run/thor-esp/loader/entries/thor.conf').unlink()
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('no loader entry: nothing to do', result.stdout)
        m.command('lsblk', 'case "$*" in *PARTTYPE*) echo /dev/vda2 0fc63daf-8483-4772-8e79-3d69d8477de4 ;; *) echo vda ;; esac')
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('no EFI system partition: nothing to do', result.stdout)

    def test_the_fat_partition_is_the_efi_system_partition_of_the_roots_disk(self):
        m = self.machine()
        m.command('mountpoint', 'exit 1')
        m.command('findmnt', 'echo /dev/sda20')
        m.command('lsblk', f'''case "$*" in
    *PARTTYPE*) printf '/dev/sda1 ebd0a0a2-b9e5-4433-87c0-68b6b72699c7\\n/dev/sda17 0fc63daf-8483-4772-8e79-3d69d8477de4\\n/dev/sda18 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\\n' ;;
    *) echo sda ;;
esac''')
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((m.root / 'mounts').read_text(), f'/dev/sda18 {m.root}/run/thor-esp\n')

    def test_a_disk_with_no_or_several_efi_system_partitions_is_refused(self):
        for listing in ['/dev/sda1 0fc63daf-8483-4772-8e79-3d69d8477de4',
                        '/dev/sda1 c12a7328-f81f-11d2-ba4b-00a0c93ec93b\\n/dev/sda2 c12a7328-f81f-11d2-ba4b-00a0c93ec93b']:
            with self.subTest(listing=listing):
                m = self.machine()
                m.command('lsblk', f'''case "$*" in *PARTTYPE*) printf '{listing}\\n' ;; *) echo sda ;; esac''')
                result = self.run_boot(m)
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn('not one EFI system partition', result.stdout)
                self.assertFalse((m.root / 'mounts').exists())

    def test_the_loaders_menu_timeout_becomes_0_and_its_other_lines_stay(self):
        m = self.machine()
        loader = m.file('run/thor-esp/loader/loader.conf', 'default thor.conf\ntimeout 3\nconsole-mode keep\n')
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(loader.read_text(), 'default thor.conf\nconsole-mode keep\ntimeout 0\n')
        # (Already 0: not written again.)
        (m.root / 'events').unlink()
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn('mv loader/loader.conf', (m.root / 'events').read_text().splitlines())
        self.assertEqual(loader.read_text(), 'default thor.conf\nconsole-mode keep\ntimeout 0\n')

    def test_a_second_run_waits_for_the_first(self):
        m = self.machine()
        source = (REPO / 'packages/thor-system/root/usr/bin/thor-boot').read_text()
        self.assertIn('/run/thor-boot.lock', source)
        # (The first run, holding the lock as thor-boot does.)
        with open(m.root / 'run/thor-boot.lock', 'w') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            second = threading.Thread(target=lambda: setattr(self, 'second', self.run_boot(m)))
            second.start()
            second.join(1.5)
            self.assertTrue(second.is_alive(), 'the second run went on while the first held the lock')
            self.assertFalse((m.root / 'events').exists())
        second.join(15)
        self.assertEqual(self.second.returncode, 0, self.second.stdout + self.second.stderr)
        self.assertEqual(self.coherent(m), '/thor-b/Image')

    def test_efi_renamed_for_rocknixs_abl_stays_renamed(self):
        m = self.machine()
        esp = m.root / 'run/thor-esp'
        (esp / 'EFI').rename(esp / 'EFI.disabled')
        result = self.run_boot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse((esp / 'EFI').exists())
        self.assertEqual((esp / 'EFI.disabled/BOOT/BOOTAA64.EFI').read_text(), 'new EFI')
        self.assertIn('EFI is renamed EFI.disabled', result.stdout)
        self.assertEqual(self.coherent(m), '/thor-b/Image')

    def test_repeated_updates_alternate_slots_without_touching_selected_files(self):
        m = self.machine()
        self.assertEqual(self.coherent(m), '/thor-a/Image')
        for expected in ['/thor-b/Image', '/thor-a/Image', '/thor-b/Image']:
            result = self.run_boot(m)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(self.coherent(m), expected)


class Modules(unittest.TestCase):
    """thor-modules across an update of linux-thor: the running kernel's and the installed one's kept and
    restored, and at boot only folders pacman says no package owns removed."""

    def machine(self, running='r1', installed='r1', owned=('r1',)):
        m = Machine()
        self.addCleanup(m.close)
        m.file('owned', ''.join(f'{m.root}/usr/lib/modules/{release}\n' for release in owned))
        m.command('uname', f'echo {running}')
        m.command('pacman', f'''case $1 in
    -Qlq) echo {m.root}/usr/lib/modules/$(cat {m.root}/installed)/Image ;;
    -Qqo)
        [ "${{FAIL_PACMAN:-0}}" != 1 ] || {{ echo "error: could not open file {m.root}/var/lib/pacman/local/ALPM_DB_VERSION" >&2; exit 1; }}
        grep -qxF "${{2%/}}" {m.root}/owned && {{ echo linux-thor; exit 0; }}
        echo "error: No package owns $2" >&2; exit 1 ;;
esac''')
        m.file('installed', installed)
        for release in {running, installed}:
            m.file(f'usr/lib/modules/{release}/kernel/module.ko', release)
        return m

    def modules(self, m, *args, **env):
        source = (REPO / 'packages/thor-system/root/usr/lib/thor/thor-modules').read_text()
        source = source.replace('/usr/lib/modules', f'{m.root}/usr/lib/modules').replace('/var/lib/thor/', f'{m.root}/var/lib/thor/')
        script = m.file('thor-modules', source)
        script.chmod(0o755)
        return subprocess.run([script, *args], env={**m.env, **env}, capture_output=True, text=True, timeout=15)

    def releases(self, m):
        return sorted(path.name for path in (m.root / 'usr/lib/modules').iterdir())

    def test_an_update_keeps_the_running_and_installed_kernels_modules(self):
        m = self.machine(running='r1', installed='r2', owned=('r2',))
        self.assertEqual(self.modules(m, 'keep').returncode, 0)
        # The update: pacman removes r2's folder and installs r3's.
        shutil.rmtree(m.root / 'usr/lib/modules/r2')
        m.file('usr/lib/modules/r3/kernel/module.ko', 'r3')
        result = self.modules(m, 'restore')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.releases(m), ['r1', 'r2', 'r3'])
        self.assertEqual((m.root / 'usr/lib/modules/r2/kernel/module.ko').read_text(), 'r2')
        self.assertIn("r2's modules kept", result.stdout)

    def test_clean_removes_only_folders_no_package_owns_besides_the_running_kernels(self):
        m = self.machine(running='r2', installed='r3', owned=('r3',))
        m.file('usr/lib/modules/r1/kernel/module.ko', 'r1')
        m.file('usr/lib/modules/.thor-kept-r3/kernel/module.ko', 'r3')
        result = self.modules(m, 'clean')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.releases(m), ['r2', 'r3'])
        self.assertIn("r1's modules removed", result.stdout)

    def test_clean_keeps_the_card_slots_kernels(self):
        m = self.machine(running='r3', installed='r3', owned=('r3',))
        m.file('usr/lib/modules/r1/kernel/module.ko', 'r1')
        m.file('usr/lib/modules/r2/kernel/module.ko', 'r2')
        m.file('var/lib/thor/boot-releases', 'r3\nr2\n')
        result = self.modules(m, 'clean')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.releases(m), ['r2', 'r3'])

    def test_clean_removes_nothing_when_pacman_fails_otherwise(self):
        m = self.machine(running='r2', installed='r3', owned=('r3',))
        m.file('usr/lib/modules/r1/kernel/module.ko', 'r1')
        result = self.modules(m, 'clean', FAIL_PACMAN='1')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(self.releases(m), ['r1', 'r2', 'r3'])
        self.assertIn('pacman failed', result.stdout)


class SwapRecovery(unittest.TestCase):
    def machine(self, existing=True):
        m = Machine()
        self.addCleanup(m.close)
        m.file('etc/fstab', '# root is on the command line\n')
        m.file('sys/class/block/mmcblk0p2/partition', '2\n')
        m.file('var/lib/.keep')
        if existing:
            m.file('swapfile', 'already-created-swap')
        m.command('findmnt', 'echo /dev/mmcblk0p2')
        m.command('lsblk', 'echo mmcblk0')
        for command in ['growpart', 'resize2fs', 'mkswap', 'sync']:
            m.command(command)
        # (thor-boot puts the resume settings on the command lines: here it records that it ran, with the
        # swap file in fstab.)
        m.command('thor-boot', f'''[ "${{FAIL_BOOT:-0}}" != 1 ] || exit 1
grep -c ' swap ' {m.root}/etc/fstab >> {m.root}/boots''')
        m.command('df', "printf 'Avail\\n32\\n'")
        m.command('fallocate', 'for last; do :; done; : > "$last"')
        m.command('swapon', f'''if [ "$1" = --show=NAME ]; then
    [ ! -e {m.root}/active ] || echo {m.root}/swapfile
    exit 0
fi
[ "${{FAIL_SWAP:-0}}" != 1 ] || exit 73
echo activation >> {m.root}/activations
touch {m.root}/active''')
        return m

    def run_firstboot(self, m, **env):
        source = (REPO / 'packages/thor-system/root/usr/lib/thor/thor-firstboot').read_text()
        return m.run(source, ['/swapfile', '/etc/', '/sys/class/block/', '/var/lib/thor-firstboot'], **env)

    def complete(self, m):
        self.assertTrue((m.root / 'var/lib/thor-firstboot').exists())
        self.assertTrue((m.root / 'active').exists())
        self.assertEqual((m.root / 'etc/fstab').read_text().count(f'{m.root}/swapfile none swap'), 1)
        self.assertEqual((m.root / 'boots').read_text().splitlines()[-1], '1')

    def test_a_created_file_is_registered_and_activated_on_retry(self):
        m = self.machine()
        for _ in range(2):
            result = self.run_firstboot(m)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.complete(m)
        self.assertEqual((m.root / 'activations').read_text(), 'activation\n')

    def test_failed_activation_is_not_marked_complete_and_can_retry(self):
        m = self.machine()
        result = self.run_firstboot(m, FAIL_SWAP='1')
        self.assertEqual(result.returncode, 73, result.stdout + result.stderr)
        self.assertFalse((m.root / 'var/lib/thor-firstboot').exists())
        self.assertFalse((m.root / 'active').exists())
        result = self.run_firstboot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.complete(m)

    def test_partial_swap_registration_is_replaced_as_a_complete_record(self):
        m = self.machine()
        m.file('etc/fstab', f'# root\n{m.root}/swapfile none')
        result = self.run_firstboot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.complete(m)

    def test_a_failed_thor_boot_keeps_firstboot_incomplete(self):
        m = self.machine()
        result = self.run_firstboot(m, FAIL_BOOT='1')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertFalse((m.root / 'var/lib/thor-firstboot').exists())
        result = self.run_firstboot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.complete(m)

    def test_new_swap_and_insufficient_space_take_distinct_paths(self):
        m = self.machine(existing=False)
        result = self.run_firstboot(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.complete(m)
        low = self.machine(existing=False)
        low.command('df', "printf 'Avail\\n8\\n'")
        result = self.run_firstboot(low)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse((low.root / 'swapfile').exists())
        self.assertFalse((low.root / 'active').exists())
        self.assertFalse((low.root / 'boots').exists())
        self.assertTrue((low.root / 'var/lib/thor-firstboot').exists())


ESP = 'c12a7328-f81f-11d2-ba4b-00a0c93ec93b'
GIB = 1024 ** 3


@unittest.skipUnless(shutil.which('sfdisk'), 'no sfdisk here')
class InternalInstall(unittest.TestCase):
    """thor-install's partitioning with util-linux's own sfdisk, on image files laid out as the Thor's
    internal storage (4096-byte sectors, Android's partitions ending in userdata) and as our SD card; the
    devices, the formatting, the copy and the chroot are stand-ins that record what they were asked."""

    def machine(self, android=None):
        m = Machine()
        self.addCleanup(m.close)
        # (Sparse files: the sizes cost nothing.)
        m.ufs = m.root / 'ufs.img'
        m.sd = m.root / 'sd.img'
        for path, size in [(m.ufs, 949 * GIB), (m.sd, 64 * GIB)]:
            with open(path, 'wb') as f:
                f.truncate(size)
        if android is None:
            android = [f'size=8MiB, type=ebd0a0a2-b9e5-4433-87c0-68b6b72699c7, name="nvdata{i}"' for i in range(1, 16)]
            android += ['size=16MiB, type=0fc63daf-8483-4772-8e79-3d69d8477de4, name="metadata"',
                        'type=0fc63daf-8483-4772-8e79-3d69d8477de4, name="userdata"']
        self.sfdisk(m, ['--sector-size', '4096', m.ufs], 'label: gpt\ntable-length: 32\n' + ''.join(f'{p}\n' for p in android))
        self.sfdisk(m, [m.sd], f'label: gpt\nstart=16MiB, size=512MiB, type={ESP}, name="system"\nname="THOR_ROOT"\n')
        m.file('etc/fstab', '# root is on the command line\n/swapfile none swap defaults 0 0\n')
        m.file('proc/self/cgroup', '0::/user.slice/user-1000.slice/session-3.scope\n')
        m.file('run/.keep')
        # sfdisk on the image files for the disks, their nodes named as the devices' would be.
        m.file('bin/sfdisk', f'''#!/bin/bash
args=() size=512
for a; do
    case $a in
        /dev/sda) args+=({m.ufs}) size=4096 ;;
        /dev/mmcblk0) args+=({m.sd}) ;;
        *) args+=("$a") ;;
    esac
done
echo "sfdisk $*" >> {m.root}/events
/usr/bin/sfdisk --sector-size $size "${{args[@]}}" | sed 's|{m.ufs}|/dev/sda|g; s|{m.sd}\\([0-9]\\)|/dev/mmcblk0p\\1|g'
exit ${{PIPESTATUS[0]}}''').chmod(0o755)
        m.command('findmnt', 'echo /dev/mmcblk0p2')
        m.command('lsblk', '''case "$*" in
    *PKNAME*) echo mmcblk0 ;;
    *NAME,TYPE*) printf '/dev/mmcblk0 disk\\n/dev/sda disk\\n/dev/sdb disk\\n' ;;
    *PARTLABEL*/dev/sda) printf '\\nnvdata1\\nuserdata\\n' ;;
    *PARTLABEL*) printf '\\nTHOR_ROOT\\n' ;;
    *MOUNTPOINTS*) echo ;;
esac''')
        m.command('blockdev', 'echo 4096')
        m.command('df', f"printf 'Used\\n{40 * GIB}\\n'")
        m.command('stat', f'echo {16 * GIB}')
        m.command('tty', 'echo /dev/pts/0')
        m.command('pgrep', 'exit 1')
        m.command('swapon')
        for name in ['systemctl', 'udevadm', 'dd', 'mkfs.vfat', 'mkswap', 'mkfs.btrfs', 'btrfs', 'mount', 'umount', 'chroot', 'cp', 'sync', 'flock']:
            m.command(name, f'echo "{name} $*" >> {m.root}/events')
        # (The copy: the card's fstab and its first boot's marker, as rsync would bring them.)
        m.command('rsync', f'''echo "rsync $*" >> {m.root}/events
case "$*" in *" / "*) mkdir -p {m.root}/run/thor-install/root/etc && /usr/bin/cp -p {m.root}/etc/fstab {m.root}/run/thor-install/root/etc/ ;; esac''')
        m.file('swapfile', 'swap')
        return m

    def sfdisk(self, m, args, text):
        subprocess.run(['sfdisk', '-q', *map(str, args)], input=text, text=True, check=True, capture_output=True)

    def run_install(self, m, answer='yes\n', *args):
        source = (REPO / 'packages/thor-system/root/usr/bin/thor-install').read_text()
        # (The paths as the script names them, not where they end others' paths: \$work/root/etc/fstab.)
        roots = ['/run/thor-install', '/run/thor-boot.lock', '/etc/fstab', '/proc/self/cgroup', '/swapfile']
        source = re.sub('(?<![\\w/])(' + '|'.join(re.escape(prefix) for prefix in roots) + ')', lambda match: f'{m.root}{match.group()}', source)
        source = source.replace('[ "$(id -u)" = 0 ]', 'true')
        script = m.file('script', source)
        return subprocess.run(['bash', script, *args], env=m.env, input=answer, capture_output=True, text=True, timeout=30)

    def table(self, m):
        out = subprocess.run(['sfdisk', '--sector-size', '4096', '--json', m.ufs], capture_output=True, text=True, check=True).stdout
        return {int(p['node'][len(str(m.ufs)):]): p for p in json.loads(out)['partitiontable']['partitions']}

    def events(self, m):
        path = m.root / 'events'
        return path.read_text().splitlines() if path.exists() else []

    def test_a_first_install_shrinks_userdata_and_lays_out_its_three_partitions_after_it(self):
        m = self.machine()
        before = self.table(m)
        result = self.run_install(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        after = self.table(m)
        mib = 256
        # userdata: 16 GiB, its start, type, GUID and name as they were; 1 to 16 untouched.
        self.assertEqual(after[17]['size'], 16 * 1024 * mib)
        for key in ['start', 'type', 'uuid', 'name']:
            self.assertEqual(after[17][key], before[17][key])
        self.assertEqual([after[n] for n in range(1, 17)], [before[n] for n in range(1, 17)])
        # Ours after it, aligned to 1 MiB: the EFI system partition, swap, Linux to the disk's end.
        boot, swap, root = after[18], after[19], after[20]
        self.assertEqual((boot['name'], boot['type'].lower(), boot['size']), ('thor-boot', ESP, 512 * mib))
        self.assertEqual((swap['name'], swap['type'].lower(), swap['size']), ('thor-swap', '0657fd6d-a4ab-43c4-84e5-0933c84b4f4f', 16 * 1024 * mib))
        self.assertEqual((root['name'], root['type'].lower()), ('thor-root', '0fc63daf-8483-4772-8e79-3d69d8477de4'))
        self.assertEqual(boot['start'] % mib, 0)
        self.assertGreaterEqual(boot['start'], after[17]['start'] + after[17]['size'])
        self.assertEqual(swap['start'], boot['start'] + boot['size'])
        self.assertEqual(root['start'], swap['start'] + swap['size'])
        self.assertGreater(root['size'] * 4096, 900 * GIB)
        events = self.events(m)
        # Android's data cleared before userdata's resize, and the session stopped before any of it.
        clears = [e for e in events if e.startswith('dd ')]
        self.assertEqual([c.split()[2] for c in clears], ['of=/dev/sda16', 'of=/dev/sda17'])
        self.assertIn(f'count={16 * 1024 * 1024}', clears[0])
        self.assertLess(events.index('systemctl stop getty@tty1.service user@*.service'), events.index(clears[0]))
        self.assertLess(events.index(clears[1]), next(i for i, e in enumerate(events) if e.startswith('sfdisk -q -N 17')))
        self.assertIn('mkfs.vfat -F 32 -n THOR-BOOT /dev/sda18', events)
        self.assertIn('mkswap -L thor-swap /dev/sda19', events)
        self.assertIn('mkfs.btrfs -q -f -L thor-root /dev/sda20', events)
        self.assertIn(f'btrfs -q subvolume create {m.root}/run/thor-install/top/@ {m.root}/run/thor-install/top/@home', events)
        self.assertIn(f'mount -o subvol=@,noatime,compress=zstd:1 /dev/sda20 {m.root}/run/thor-install/root', events)
        self.assertIn(f'mount -o subvol=@home,noatime,compress=zstd:1 /dev/sda20 {m.root}/run/thor-install/root/home', events)
        copy = next(e for e in events if e.startswith('rsync') and ' / ' in e)
        for excluded in ['/home/*', f'{m.root}/swapfile', '/etc/sudoers.d/90-bringup', '/etc/thor/no-session*', '/usr/bin/clamshell.packaged']:
            self.assertIn(f'--exclude={excluded} ', copy)
        self.assertIn('-aHAXx --numeric-ids', copy)
        # The copy's fstab: the card's swap file gone; root, home and swap by PARTUUID.
        rootid, swapid = root['uuid'].lower(), swap['uuid'].lower()
        self.assertEqual((m.root / 'run/thor-install/root/etc/fstab').read_text(),
                         '# root is on the command line\n'
                         f'PARTUUID={rootid} / btrfs subvol=@,noatime,compress=zstd:1 0 0\n'
                         f'PARTUUID={rootid} /home btrfs subvol=@home,noatime,compress=zstd:1 0 0\n'
                         f'PARTUUID={swapid} none swap defaults 0 0\n')
        self.assertTrue((m.root / 'run/thor-install/root/var/lib/thor-firstboot').exists())
        # The card's boot files into the new boot partition; then thor-boot in the copy.
        self.assertIn(f'mount /dev/mmcblk0p1 {m.root}/run/thor-install/sd-boot', events)
        self.assertIn(f'cp -r {m.root}/run/thor-install/sd-boot/. {m.root}/run/thor-install/boot/', events)
        self.assertIn(f'chroot {m.root}/run/thor-install/root thor-boot', events)
        self.assertLess(events.index(f'mount --bind /run {m.root}/run/thor-install/root/run'), events.index(f'chroot {m.root}/run/thor-install/root thor-boot'))
        self.assertIn('power off', result.stdout)
        # The card itself: never written.
        self.assertFalse([e for e in events if e.startswith('sfdisk') and '/dev/mmcblk0' in e and ' -d ' not in f' {e} '])

    def test_a_second_run_keeps_userdata_and_lays_out_its_own_partitions_anew(self):
        m = self.machine()
        self.assertEqual(self.run_install(m).returncode, 0)
        first = self.table(m)
        (m.root / 'events').unlink()
        result = self.run_install(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('16 GiB already: kept', result.stdout)
        second = self.table(m)
        self.assertEqual(second[17], first[17])
        self.assertEqual([second[n]['name'] for n in (18, 19, 20)], ['thor-boot', 'thor-swap', 'thor-root'])
        self.assertNotEqual(second[20]['uuid'], first[20]['uuid'])
        self.assertFalse([e for e in self.events(m) if e.startswith('dd ')])

    def test_a_different_userdata_size_clears_android_again(self):
        m = self.machine()
        self.assertEqual(self.run_install(m).returncode, 0)
        (m.root / 'events').unlink()
        result = self.run_install(m, 'yes\n', '--userdata', '32')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.table(m)[17]['size'], 32 * 1024 * 256)
        self.assertEqual(len([e for e in self.events(m) if e.startswith('dd ')]), 2)

    def test_what_it_refuses_leaves_the_disk_and_the_session_as_they_were(self):
        android = [f'size=8MiB, name="nvdata{i}"' for i in range(1, 16)] + ['size=16MiB, name="metadata"']
        cases = [
            ('a partition after userdata', android + ['size=64GiB, name="userdata"', 'size=1GiB, name="other"'], {}, 'partitions after userdata'),
            ('no metadata', [f'size=8MiB, name="nvdata{i}"' for i in range(1, 16)] + ['name="userdata"'], {}, 'no partition named metadata'),
            ('not confirmed', None, {'answer': 'no\n'}, 'nothing changed'),
            ('from the session', None, {'cgroup': '0::/user.slice/user-1000.slice/user@1000.service/app.slice/foot.scope\n'}, 'not from a terminal in the session'),
            ('too small', None, {'args': ['--userdata', '920']}, 'thor-root would have'),
            ('a size that is not a number', None, {'args': ['--userdata', '16G']}, 'whole number of GiB'),
            ('in use', None, {'mounted': True}, 'is in use'),
        ]
        for name, layout, how, said in cases:
            with self.subTest(name):
                m = self.machine(layout)
                if 'cgroup' in how:
                    m.file('proc/self/cgroup', how['cgroup'])
                if how.get('mounted'):
                    m.command('lsblk', '''case "$*" in
    *PKNAME*) echo mmcblk0 ;;
    *NAME,TYPE*) printf '/dev/mmcblk0 disk\\n/dev/sda disk\\n' ;;
    *PARTLABEL*/dev/sda) echo userdata ;;
    *MOUNTPOINTS*) printf '\\n/mnt\\n' ;;
esac''')
                before = self.table(m)
                result = self.run_install(m, how.get('answer', 'yes\n'), *how.get('args', []))
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn(said, result.stderr)
                self.assertEqual(self.table(m), before)
                self.assertFalse([e for e in self.events(m) if not e.startswith('sfdisk -d')])

    def test_internal_storage_is_found_only_off_the_roots_disk(self):
        m = self.machine()
        m.command('findmnt', 'echo /dev/sda20')
        m.command('lsblk', '''case "$*" in
    *PKNAME*) echo sda ;;
    *NAME,TYPE*) printf '/dev/mmcblk0 disk\\n/dev/sda disk\\n' ;;
    *PARTLABEL*/dev/sda) echo userdata ;;
esac''')
        result = self.run_install(m)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('runs from internal storage already', result.stderr)


class BootImage(unittest.TestCase):
    def test_a_command_line_past_511_bytes_is_written_with_a_warning(self):
        m = Machine()
        self.addCleanup(m.close)
        image = {'kernel': b'k', 'ramdisk': b'r', 'second': b'', 'kernel_addr': 0, 'ramdisk_addr': 0, 'second_addr': 0,
                 'tags_addr': 0, 'page': 4096, 'os_version': 0, 'name': b'Thor'}
        for length, warned in [(511, False), (600, True)]:
            with self.subTest(length=length):
                stderr = io.StringIO()
                with contextlib.redirect_stderr(stderr):
                    bootimg.write({**image, 'cmdline': 'x' * length}, m.root / 'KERNEL')
                self.assertEqual('ABL may not read' in stderr.getvalue(), warned, stderr.getvalue())
                self.assertEqual(bootimg.read(m.root / 'KERNEL')['cmdline'], 'x' * length)


class SystemInstall(unittest.TestCase):
    """The install scripts: the services the device needs enabled at the first install; units added after
    the first version enabled when upgrading from before them, and only then."""

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_units_are_enabled_coming_from_versions_before_them(self):
        for before, enabled in [('r402.abc1234-1', ['thor-old-modules', 'thor-drivers', 'thor-account']),
                                ('r403.abc1234-1', ['thor-drivers', 'thor-account']), ('r410.abc1234-1', ['thor-drivers', 'thor-account']),
                                ('r411.abc1234-1', ['thor-account']), ('r1954.abc1234-1', ['thor-account']), ('r1955.abc1234-1', [])]:
            with self.subTest(before=before):
                m = Machine()
                self.addCleanup(m.close)
                m.command('systemctl', f'echo "${{2%.service}}" >> {m.root}/enabled')
                script = (REPO / 'packages/thor-system/thor-system.install').read_text()
                result = subprocess.run(['bash', '-c', f'{script}\npost_upgrade r999.abc1234-1 {before}'], env=m.env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                path = m.root / 'enabled'
                self.assertEqual(path.read_text().split() if path.exists() else [], enabled)


    def test_a_first_install_enables_the_services_the_device_needs(self):
        for package, enabled in [('thor-system', ['thor-selftest', 'thor-firstboot', 'thor-old-modules', 'thor-drivers', 'thor-account', 'systemd-timesyncd']),
                                 ('thor-session', ['--global', 'thor-udiskie', 'NetworkManager', 'bluetooth'])]:
            with self.subTest(package=package):
                m = Machine()
                self.addCleanup(m.close)
                m.command('systemctl', f'for unit; do [ "$unit" = enable ] || echo "${{unit%.service}}"; done >> {m.root}/enabled')
                script = (REPO / f'packages/{package}/{package}.install').read_text()
                result = subprocess.run(['bash', '-c', f'{script}\npost_install r999.abc1234-1'], env=m.env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((m.root / 'enabled').read_text().split(), enabled)


class RegistryRecovery(unittest.TestCase):
    def machine(self):
        m = Machine()
        self.addCleanup(m.close)
        m.file('usr/share/thor/sensors/config/fixture.json', '{}')
        m.file('usr/share/thor/sensors/sns_reg.conf', 'version=1\n')
        m.file('usr/share/thor/sensors/dsp/adsp/sns_tppe.so', 'fixture')
        m.file('sys/devices/soc0/soc_id', '603')
        m.command('udevadm')
        m.command('sync')
        generator = m.file('usr/lib/thor/sensors/sscregistrygen', f'''#!/bin/sh
for last; do :; done
printf generated >> {m.root}/generation-calls
printf config > "$last/aaa.config"
[ "${{FAIL_GENERATION:-0}}" != 1 ] || exit 73
printf marker > "$last/sh5001_0_platform.config"
printf tail > "$last/zzz.config"
''')
        generator.chmod(0o755)
        m.command('mv', '[ "${FAIL_PUBLISH:-0}" != 1 ] || exit 74\nexec /usr/bin/mv "$@"')
        return m

    def run_registry(self, m, **env):
        source = (REPO / 'packages/thor-sensors/thor-sensors').read_text()
        return m.run(source, ['/usr/share/thor/sensors', '/var/lib/thor-sensors', '/usr/lib/thor/sensors', '/sys/devices/soc0/'], **env)

    def complete(self, m):
        reg = m.root / 'var/lib/thor-sensors/registry'
        self.assertEqual(sorted(path.name for path in reg.iterdir()), ['aaa.config', 'sh5001_0_platform.config', 'zzz.config'])
        self.assertEqual((reg / 'zzz.config').read_text(), 'tail')

    def test_generation_and_publication_failures_leave_no_partial_registry(self):
        for failure in ['FAIL_GENERATION', 'FAIL_PUBLISH']:
            with self.subTest(failure=failure):
                m = self.machine()
                result = self.run_registry(m, **{failure: '1'})
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse((m.root / 'var/lib/thor-sensors/registry').exists())
                self.assertEqual(list((m.root / 'var/lib/thor-sensors').glob('registry.new.*')), [])
                result = self.run_registry(m)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.complete(m)

    def test_existing_calibration_is_preserved_without_regeneration(self):
        m = self.machine()
        result = self.run_registry(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        m.file('var/lib/thor-sensors/registry/aaa.config', 'learned calibration')
        before = (m.root / 'generation-calls').read_text()
        result = self.run_registry(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((m.root / 'generation-calls').read_text(), before)
        self.assertEqual((m.root / 'var/lib/thor-sensors/registry/aaa.config').read_text(), 'learned calibration')

    def test_empty_registry_can_be_replaced_but_unknown_partial_data_is_preserved(self):
        m = self.machine()
        (m.root / 'var/lib/thor-sensors/registry').mkdir(parents=True)
        result = self.run_registry(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.complete(m)
        partial = self.machine()
        file = partial.file('var/lib/thor-sensors/registry/aaa.config', 'possibly learned calibration')
        result = self.run_registry(partial)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(file.read_text(), 'possibly learned calibration')
        self.assertFalse((partial.root / 'generation-calls').exists())


class Account(unittest.TestCase):
    """thor-account against a stub shadow entry: what counts as a password, the paths it guards, and the
    status it records in /run/thor-account (at boot, and after each change)."""

    def machine(self, hash):
        m = Machine()
        self.addCleanup(m.close)
        m.file('hash', hash)
        m.file('password', 'current-password')
        m.command('id', 'echo thor')
        m.command('getent', f'printf "thor:%s:20000:0:99999:7:::\\n" "$(cat {m.root}/hash)"')
        m.command('chpasswd', f'IFS= read -r line; echo "$line" >> {m.root}/chpasswd; printf "%s" "${{line#thor:}}" > {m.root}/password; printf \'$6$set\' > {m.root}/hash')
        m.command('runuser', f'[ "$(tr -d "\\0")" = "$(cat {m.root}/password)" ]')
        # (sshd's enabling kept in a file; the reads not logged.)
        m.command('systemctl', f'case $* in *is-enabled*) [ -e {m.root}/sshd-enabled ]; exit ;; esac; echo "$*" >> {m.root}/systemctl; '
                               f'case $* in "enable --now -q sshd") touch {m.root}/sshd-enabled ;; "disable --now -q sshd") rm -f {m.root}/sshd-enabled ;; esac')
        (m.root / 'run').mkdir()
        return m

    def account(self, m, *args, stdin='', pkexec=True):
        source = (REPO / 'packages/thor-system/root/usr/lib/thor/thor-account').read_text()
        script = m.file('script', source.replace('/run/thor-account', f'{m.root}/run/thor-account'))
        env = {**m.env, 'PKEXEC_UID': '1000'} if pkexec else {k: v for k, v in m.env.items() if k != 'PKEXEC_UID'}
        return subprocess.run(['bash', script, *args], input=stdin, env=env, capture_output=True, text=True, timeout=15)

    def recorded(self, m):
        path = m.root / 'run/thor-account'
        return path.read_text() if path.exists() else None

    def log(self, m, name):
        path = m.root / name
        return path.read_text() if path.exists() else ''

    LOCKED = ['', '!', '!!', '!$6$salt$hash', '*', '!*']
    SET = ['$6$salt$hash', '$y$j9T$salt$hash']

    def test_status_reads_locked_and_starred_hashes_as_none_and_real_hashes_as_set(self):
        for hash, expected in [(h, 'none') for h in self.LOCKED] + [(h, 'set') for h in self.SET]:
            with self.subTest(hash=hash):
                result = self.account(self.machine(hash), 'status')
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, f'password {expected}\nssh off\n')

    def test_first_password_is_set_without_the_current_one_and_then_reads_as_set(self):
        for hash in self.LOCKED:
            with self.subTest(hash=hash):
                m = self.machine(hash)
                result = self.account(m, 'password', stdin='new-password\n')
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.log(m, 'chpasswd'), 'thor:new-password\n')
                self.assertEqual(self.account(m, 'status').stdout, 'password set\nssh off\n')

    def test_a_set_password_is_changed_only_with_the_current_one(self):
        for hash in self.SET:
            with self.subTest(hash=hash):
                m = self.machine(hash)
                result = self.account(m, 'password', stdin='new-password\n')
                self.assertEqual((result.returncode, result.stderr), (1, 'failed\n'))
                result = self.account(m, 'password', stdin='wrong-password\nnew-password\n')
                self.assertEqual((result.returncode, result.stderr), (1, 'wrong password\n'))
                self.assertEqual(self.log(m, 'chpasswd'), '')
                result = self.account(m, 'password', stdin='current-password\nnew-password\n')
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.log(m, 'chpasswd'), 'thor:new-password\n')

    def test_ssh_on_needs_a_set_password(self):
        for hash in self.LOCKED:
            with self.subTest(hash=hash):
                m = self.machine(hash)
                result = self.account(m, 'ssh', 'on')
                self.assertEqual((result.returncode, result.stderr), (1, 'set a password first\n'))
                self.assertEqual(self.log(m, 'systemctl'), '')
        for hash in self.SET:
            with self.subTest(hash=hash):
                m = self.machine(hash)
                result = self.account(m, 'ssh', 'on')
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.log(m, 'systemctl'), 'enable --now -q sshd\n')


    def test_record_at_boot_writes_the_status_readable_by_all(self):
        m = self.machine('$6$salt$hash')
        result = self.account(m, 'record', pkexec=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.recorded(m), 'password set\nssh off\n')
        self.assertEqual((m.root / 'run/thor-account').stat().st_mode & 0o777, 0o644)
        self.assertEqual(sorted(p.name for p in (m.root / 'run').iterdir()), ['thor-account'], 'no file left beside it')

    def test_each_change_records_the_status_again_by_renaming_over_it(self):
        m = self.machine('!')
        self.account(m, 'record', pkexec=False)
        self.assertEqual(self.recorded(m), 'password none\nssh off\n')
        os.link(m.root / 'run/thor-account', m.root / 'before')
        result = self.account(m, 'password', stdin='new-password\n')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.recorded(m), 'password set\nssh off\n')
        self.assertEqual((m.root / 'before').read_text(), 'password none\nssh off\n', 'replaced, not written in place')
        self.assertEqual(self.account(m, 'ssh', 'on').returncode, 0)
        self.assertEqual(self.recorded(m), 'password set\nssh on\n')
        self.assertEqual(self.account(m, 'ssh', 'off').returncode, 0)
        self.assertEqual(self.recorded(m), 'password set\nssh off\n')
        # A change refused records too (whatever it left).
        (m.root / 'run/thor-account').unlink()
        result = self.account(m, 'password', stdin='wrong-password\nnewer-password\n')
        self.assertEqual((result.returncode, result.stderr), (1, 'wrong password\n'))
        self.assertEqual(self.recorded(m), 'password set\nssh off\n')
        self.assertEqual(sorted(p.name for p in (m.root / 'run').iterdir()), ['thor-account'])

    def test_a_status_that_cant_be_recorded_removes_the_file_and_says_so(self):
        m = self.machine('$6$salt$hash')
        self.account(m, 'record', pkexec=False)
        m.command('mv', 'exit 1')
        result = self.account(m, 'record', pkexec=False)
        self.assertEqual(result.returncode, 1)
        self.assertIn("couldn't write", result.stderr)
        self.assertEqual(list((m.root / 'run').iterdir()), [], 'neither the old file nor the new one left')
        # After a change, the change's own result stands.
        result = self.account(m, 'ssh', 'on')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.recorded(m), None)

    def test_record_through_pkexec_needs_a_caller_and_status_without_one_fails(self):
        m = self.machine('$6$salt$hash')
        result = self.account(m, 'status', pkexec=False)
        self.assertEqual((result.returncode, result.stderr), (1, 'failed\n'))
        self.assertEqual(self.account(m, 'record').returncode, 0)
        self.assertEqual(self.recorded(m), 'password set\nssh off\n')


class PanelCalibrationReaders(unittest.TestCase):
    """Root's readers of /var/lib/thor/panel-calibration, which the power group writes."""

    def machine(self):
        m = Machine()
        self.addCleanup(m.close)
        m.file('sys/bus/mipi-dsi/devices/dsi0/frame_len_120', '52\n')
        m.file('sys/bus/mipi-dsi/devices/dsi0/frame_len_60', '2000\n')
        m.file('secret', 'root:$6$secret:20000::::::\n')
        for command in ['systemctl', 'journalctl', 'runuser', 'loginctl', 'nmcli', 'NetworkManager', 'swapon',
                        'lsblk', 'findmnt', 'mount', 'mountpoint', 'pacman', 'sync', 'id']:
            m.command(command, 'exit 1')
        return m

    def selftest(self, m):
        source = (REPO / 'packages/thor-system/root/usr/bin/thor-selftest').read_text()
        source = re.sub('/sys/bus/mipi-dsi/|/var/lib/thor/|/var/log/', lambda match: f'{m.root}{match.group()}', source)
        script = m.file('script', source)
        result = subprocess.run(['bash', script, '--now'], env=m.env, capture_output=True, text=True, timeout=15)
        return [line for line in result.stdout.splitlines() if 'frame lengths' in line]

    def apply(self, m):
        source = (REPO / 'packages/thor-system/root/usr/lib/thor/panel-calibration').read_text()
        script = m.file('script', re.sub('/var/lib/thor/', f'{m.root}/var/lib/thor/', source))
        return subprocess.run(['sh', script, m.root / 'sys/bus/mipi-dsi/devices/dsi0'], env=m.env, capture_output=True, text=True, timeout=15)

    def test_a_symlink_or_empty_file_reads_as_uncalibrated_and_a_regular_file_as_its_values(self):
        for kind in ['symlink', 'empty', 'regular']:
            with self.subTest(kind=kind):
                m = self.machine()
                saved = m.root / 'var/lib/thor/panel-calibration'
                saved.parent.mkdir(parents=True)
                if kind == 'symlink':
                    saved.symlink_to(m.root / 'secret')
                elif kind == 'empty':
                    saved.write_text('')
                else:
                    saved.write_text('frame_len_120=53\nframe_len_60=2010\n')
                lines = self.selftest(m)
                self.assertEqual(len(lines), 1, lines)
                if kind == 'regular':
                    self.assertTrue(lines[0].endswith('(frame_len_120=53 frame_len_60=2010 )'), lines)
                else:
                    self.assertTrue(lines[0].endswith('(uncalibrated)'), lines)

    def test_a_login_shell_other_than_bash_is_a_failure(self):
        for shell, line in [('/bin/bash', 'ok'), ('/usr/bin/bash', 'ok'), ('/usr/bin/fish', 'FAIL')]:
            with self.subTest(shell=shell):
                m = self.machine()
                m.command('getent', f'echo "thor:x:1000:1000::/home/thor:{shell}"')
                source = (REPO / 'packages/thor-system/root/usr/bin/thor-selftest').read_text()
                result = subprocess.run(['bash', m.file('script', source), '--now'], env=m.env, capture_output=True, text=True, timeout=15)
                lines = [text for text in result.stdout.splitlines() if 'login shell' in text]
                self.assertEqual(len(lines), 1, result.stdout)
                self.assertTrue(lines[0].startswith(line), lines)

    def test_the_driver_files_are_written_only_from_a_regular_file(self):
        for kind in ['symlink', 'regular']:
            with self.subTest(kind=kind):
                m = self.machine()
                values = 'frame_len_120=53\nframe_len_60=2010\n'
                saved = m.root / 'var/lib/thor/panel-calibration'
                saved.parent.mkdir(parents=True)
                if kind == 'symlink':
                    m.file('elsewhere', values)
                    saved.symlink_to(m.root / 'elsewhere')
                else:
                    saved.write_text(values)
                result = self.apply(m)
                self.assertEqual(result.returncode, 0, result.stderr)
                panel = m.root / 'sys/bus/mipi-dsi/devices/dsi0'
                expected = ('53\n', '2010\n') if kind == 'regular' else ('52\n', '2000\n')
                self.assertEqual(((panel / 'frame_len_120').read_text(), (panel / 'frame_len_60').read_text()), expected)

    def test_a_tinting_frame_len_120_is_applied_as_the_multiple_of_4_below_and_logged(self):
        # (Armada #874: 120 Hz values that leave 2 by 4 tint; 60 Hz isn't known to.)
        for value, applied in [('58', '56\n'), ('66', '64\n'), ('56', '56\n'), ('59', '59\n'), ('53', '53\n')]:
            with self.subTest(value=value):
                m = self.machine()
                m.command('logger', f'echo "$*" >> {m.root}/logger')
                m.file('var/lib/thor/panel-calibration', f'frame_len_120={value}\nframe_len_60=2010\n')
                result = self.apply(m)
                self.assertEqual(result.returncode, 0, result.stderr)
                panel = m.root / 'sys/bus/mipi-dsi/devices/dsi0'
                self.assertEqual(((panel / 'frame_len_120').read_text(), (panel / 'frame_len_60').read_text()), (applied, '2010\n'))
                logged = (m.root / 'logger').read_text() if (m.root / 'logger').exists() else ''
                if applied != f'{value}\n':
                    self.assertIn(f'-p user.warning frame_len_120={value} tints the panel', logged)
                    self.assertIn('tints the panel', result.stderr)
                else:
                    self.assertEqual(logged, '')


class FfmpegCheck(unittest.TestCase):
    """thor-ffmpeg-check, pacman's check before a transaction: with our ffmpeg installed, a transaction
    leaving it behind another repository's newer one is stopped; every other goes ahead."""

    HOOK = REPO / 'packages/thor-system/root/usr/share/libalpm/hooks/20-thor-ffmpeg.hook'

    def check(self, targets, installed='2:9.0.2-3.1', thor='2:9.0.2-3.1', extra='2:9.0.2-4', sl_fails=False):
        m = Machine()
        self.addCleanup(m.close)
        listed = [f'thor clamshell r1-1'] + ([f'thor ffmpeg {thor}'] if thor else []) + ['core glibc 2.42-1'] \
            + ([f'extra ffmpeg {extra}'] if extra else []) + ['extra mpv 1:0.41.0-7', 'alarm ffmpeg 2:1-1']
        m.file('listed', ''.join(f'{line}\n' for line in listed))
        m.command('pacman', f'''case $1 in
    -Q) [ -n "{installed or ''}" ] && echo "ffmpeg {installed}" || {{ echo "error: package 'ffmpeg' was not found" >&2; exit 1; }} ;;
    -Sl) [ {int(sl_fails)} = 0 ] || exit 1; cat {m.root}/listed ;;
esac
''')
        script = REPO / 'packages/thor-system/root/usr/lib/thor/thor-ffmpeg-check'
        return subprocess.run([script], input=''.join(f'{t}\n' for t in targets), env=m.env, capture_output=True, text=True, timeout=15)

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_a_transaction_leaving_ours_behind_theirs_newer_is_stopped_saying_the_way_out(self):
        result = self.check(['libvpx', 'mesa'])
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("isn't out yet for extra's\nnewer 2:9.0.2-4", result.stderr)
        self.assertIn('    sudo pacman -S extra/ffmpeg\n    sudo pacman -Syu\n', result.stderr)

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_every_other_transaction_goes_ahead(self):
        for case, kwargs in [('ffmpeg itself among the targets: theirs, the way out, or ours of theirs', dict(targets=['libvpx', 'ffmpeg'])),
                             ("theirs not newer than [thor]'s", dict(targets=['mesa'], extra='2:9.0.2-3')),
                             ('ffmpeg not installed', dict(targets=['mesa'], installed=None)),
                             ('theirs installed', dict(targets=['mesa'], installed='2:9.0.2-3')),
                             ('theirs installed, of a release of theirs ending in .1', dict(targets=['mesa'], installed='2:9.0.2-4.1', extra='2:9.0.2-4.1')),
                             ('[thor] without ffmpeg', dict(targets=['mesa'], thor=None)),
                             ('no other repository with ffmpeg but alarm, older', dict(targets=['mesa'], extra=None))]:
            with self.subTest(case=case):
                result = self.check(**kwargs)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, '')

    def test_the_check_failing_lets_the_transaction_go_ahead_said(self):
        result = self.check(['mesa'], sl_fails=True)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stderr, 'thor-ffmpeg-check: pacman -Sl failed: not checked\n')

    def test_the_hook_runs_it_before_every_install_and_upgrade_with_the_targets_and_aborts_on_failure(self):
        lines = [line.strip() for line in self.HOOK.read_text().splitlines() if line.strip() and not line.startswith('#')]
        for line in ['Operation = Install', 'Operation = Upgrade', 'Target = *', 'When = PreTransaction',
                     'Exec = /usr/lib/thor/thor-ffmpeg-check', 'NeedsTargets', 'AbortOnFail']:
            self.assertIn(line, lines)
        self.assertTrue(os.access(REPO / 'packages/thor-system/root/usr/lib/thor/thor-ffmpeg-check', os.X_OK))


class SelftestShadowed(unittest.TestCase):
    """thor-selftest on a package of [thor]'s that another repository has too (ffmpeg: Arch Linux ARM's
    with our patch): a failure once theirs is newer."""

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_ours_older_than_the_other_repositorys_is_a_failure(self):
        for theirs, line in [('2:9.0.2-3', 'ok    [thor]\'s ffmpeg 2:9.0.2-3.1, not older than extra\'s 2:9.0.2-3'),
                             ('2:9.0.2-4', 'FAIL  [thor]\'s ffmpeg 2:9.0.2-3.1 is older than extra\'s 2:9.0.2-4: while ours is installed, '
                                           'updates wait for [thor]\'s of theirs; or take theirs: sudo pacman -S extra/ffmpeg')]:
            with self.subTest(theirs=theirs):
                m = Machine()
                self.addCleanup(m.close)
                for command in ['systemctl', 'journalctl', 'runuser', 'loginctl', 'nmcli', 'NetworkManager', 'swapon',
                                'lsblk', 'findmnt', 'mount', 'mountpoint', 'sync', 'id']:
                    m.command(command, 'exit 1')
                m.command('pacman', f'''[ "$1" = -Sl ] || exit 1
printf '%s\\n' 'thor clamshell r1-1 [installed]' 'thor ffmpeg 2:9.0.2-3.1 [installed]' 'core glibc 2.42-1' 'extra ffmpeg {theirs}' 'extra mpv 1:0.41.0-7'
''')
                source = (REPO / 'packages/thor-system/root/usr/bin/thor-selftest').read_text()
                result = subprocess.run(['bash', m.file('script', source), '--now'], env=m.env, capture_output=True, text=True, timeout=15)
                self.assertEqual([text for text in result.stdout.splitlines() if "ffmpeg" in text], [line], result.stdout + result.stderr)


class PanelCalibrationTool(unittest.TestCase):
    """thor-panel-calibration's values: never a tinting frame_len_120 (Armada #874), written or saved."""

    RATES = [
        {'hz': 60, 'attribute': 'frame_len_60', 'tints_at_2_mod_4': False},
        {'hz': 120, 'attribute': 'frame_len_120', 'tints_at_2_mod_4': True},
    ]

    def tool(self):
        loader = importlib.machinery.SourceFileLoader('panel_calibration', str(REPO / 'packages/thor-system/root/usr/bin/thor-panel-calibration'))
        spec = importlib.util.spec_from_loader('panel_calibration', loader)
        module = importlib.util.module_from_spec(spec)
        loader.exec_module(module)
        return module

    def test_only_a_tinting_value_is_moved_to_the_multiple_of_4_below_and_said(self):
        tool = self.tool()
        for rate, value, expected in [(1, 58, 56), (1, 54, 52), (1, 56, 56), (1, 59, 59), (1, 57, 57), (0, 2010, 2010)]:
            with self.subTest(attribute=self.RATES[rate]['attribute'], value=value):
                stderr = io.StringIO()
                with contextlib.redirect_stderr(stderr):
                    self.assertEqual(tool.untinted(self.RATES[rate], value), expected)
                self.assertEqual('tints the panel' in stderr.getvalue(), value != expected)

    def test_a_kept_tinting_value_is_saved_untinted_beside_the_rate_found(self):
        tool = self.tool()
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / 'panel-calibration'
            path.write_text('frame_len_120=58\nframe_len_60=2002\n')
            with contextlib.redirect_stderr(io.StringIO()):
                tool.save(path, self.RATES, {60: 2000})
            self.assertEqual(path.read_text(), 'frame_len_120=56\nframe_len_60=2000\n')
            with contextlib.redirect_stderr(io.StringIO()):
                tool.save(path, self.RATES, {120: 62})
            self.assertEqual(path.read_text(), 'frame_len_120=60\nframe_len_60=2000\n')


class DevicePacman(unittest.TestCase):
    def test_the_device_requires_thor_s_database_and_packages_signed(self):
        line = next(line for line in (REPO / 'tools/image/thor-image.sh').read_text().splitlines() if 's||[thor]' in line)
        m = Machine()
        self.addCleanup(m.close)
        m.file('etc/pacman.conf', '[options]\nSigLevel = Required DatabaseOptional\n\n[core]\nInclude = /etc/pacman.d/mirrorlist\n')
        result = subprocess.run(['bash', '-c', line], env={**m.env, 'ROOT': str(m.root), 'SERVER': 'https://example/thor'}, capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, result.stderr)
        sections, name = {}, None
        for text in (m.root / 'etc/pacman.conf').read_text().splitlines():
            if text.startswith('['):
                name = text.strip('[]')
                sections[name] = {}
            elif '=' in text and name:
                key, value = (part.strip() for part in text.split('=', 1))
                sections[name][key] = value
        self.assertEqual(list(sections), ['options', 'thor', 'core'])
        self.assertEqual(sections['thor'], {'SigLevel': 'Required', 'Server': 'https://example/thor'})


class MaintenancePass(unittest.TestCase):
    """thor-maintain's shared sudo timestamp file, with stub sudo, systemd-run and claude."""

    def machine(self):
        m = Machine()
        self.addCleanup(m.close)
        m.file('etc/sudoers.d/.keep')
        m.file('home/.keep')
        # sudo runs the command as the test's user; -n fails once the timestamp has expired.
        m.command('sudo', f'''while :; do
    case $1 in
        -n) [ ! -e {m.root}/expired ] || exit 1; shift ;;
        -S) IFS= read -r _; shift ;;
        -p) shift 2 ;;
        -k | -v) exit 0 ;;
        *) break ;;
    esac
done
exec "$@"''')
        m.command('visudo')
        # (The refresher's wait, which would hold the output open.)
        m.command('sleep', 'exit 1')
        m.command('systemd-run', 'while [ "${1#-}" != "$1" ]; do shift; done; setsid "$@" > /dev/null 2>&1 < /dev/null &')
        # The pass: the file is in place while it runs, and the device sleeps past the timestamp.
        m.command('claude', f'cat {m.root}/etc/sudoers.d/zz-thor-maintenance > {m.root}/during; touch {m.root}/expired')
        return m

    def test_the_sudoers_file_goes_when_the_pass_ends_though_the_timestamp_expired(self):
        m = self.machine()
        source = (REPO / 'packages/thor-session/root/usr/bin/thor-maintain').read_text().replace('/etc/sudoers.d', f'{m.root}/etc/sudoers.d')
        script = m.file('script', source)
        env = {**m.env, 'HOME': str(m.root / 'home'), 'XDG_RUNTIME_DIR': str(m.root), 'XDG_DATA_HOME': str(m.root / 'home')}
        result = subprocess.run(['bash', script], input='password\n\n', env=env, capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((m.root / 'during').read_text(), 'Defaults:%wheel timestamp_type=global\n')
        file = m.root / 'etc/sudoers.d/zz-thor-maintenance'
        for _ in range(50):
            if not file.exists():
                break
            time.sleep(0.1)
        self.assertFalse(file.exists())
        self.assertEqual([p.name for p in (m.root / 'etc/sudoers.d').iterdir()], ['.keep'])


class Publish(unittest.TestCase):
    """repo.sh publish with a stub gh: only what the release lacks or has at another size is uploaded, each
    signature before its file, the database last."""

    # The database's entries: each package's name and what it depends on.
    PACKAGES = {'thor': ['thor-system>=1', 'turnip-devel', 'glibc'], 'thor-system': ['bash'], 'turnip-devel': []}

    def machine(self, released, packages=PACKAGES, versions={}):
        m = Machine()
        self.addCleanup(m.close)
        repo = m.root / 'cache/thor-vm/repo/thor'
        for name, text in [('a-1-1-any.pkg.tar.zst', 'same'), ('a-1-1-any.pkg.tar.zst.sig', 's'), ('b-2-1-any.pkg.tar.zst', 'new'),
                           ('b-2-1-any.pkg.tar.zst.sig', 's'), ('thor.db.sig', 'sig2'),
                           ('thor.files', 'files'), ('thor.files.sig', 'f')]:
            m.file(f'cache/thor-vm/repo/thor/{name}', text)
        self.database(repo / 'thor.db', packages, versions)
        (repo / 'thor.db.tar.zst').symlink_to('thor.db')
        m.file('released', ''.join(f'{name} {size}\n' for name, size in released))
        m.command('gpg')
        m.command('gh', f'''case "$1 $2" in
    "release view") case $* in *size*) cat {m.root}/released ;; *--json*) cut -d' ' -f1 {m.root}/released ;; esac ;;
    "release upload") shift 5; [ "$1" = --clobber ] && shift; echo "upload $*" >> {m.root}/calls ;;
    "release delete-asset") echo "delete $4" >> {m.root}/calls ;;
    "release download") while [ $# -gt 0 ]; do [ "$1" = -D ] && dir=$2; shift; done
        [ -f {m.root}/released.db ] && cp {m.root}/released.db "$dir/thor.db" ;;
esac''')
        return m

    @staticmethod
    def database(path, packages, versions={}):
        with tarfile.open(path, 'w:gz') as db:
            for name, depends in packages.items():
                version = versions.get(name, '1-1')
                desc = f'%NAME%\n{name}\n\n%VERSION%\n{version}\n\n' + (f'%DEPENDS%\n' + ''.join(f'{d}\n' for d in depends) + '\n' if depends else '')
                info = tarfile.TarInfo(f'{name}-{version}/desc')
                info.size = len(desc.encode())
                db.addfile(info, io.BytesIO(desc.encode()))

    @staticmethod
    def mirror(m, theirs):  # Arch Linux ARM's repositories, with their ffmpeg THEIRS (None: none)
        mirror = m.root / 'alarm'
        for r in ['core', 'extra', 'alarm']:
            (mirror / r).mkdir(parents=True)
            with tarfile.open(mirror / r / f'{r}.db', 'w:gz') as db:
                if r == 'extra' and theirs:
                    info = tarfile.TarInfo(f'ffmpeg-{theirs}')
                    info.type = tarfile.DIRTYPE
                    db.addfile(info)
        return f'file://{mirror}'

    def publish(self, m, *args, **extra):
        env = {**m.env, 'XDG_CACHE_HOME': str(m.root / 'cache'), 'HOME': str(m.root), **extra}
        env.pop('THOR_REPO_DIR', None)
        return subprocess.run(['bash', REPO / 'tools/repo/repo.sh', 'publish', *args], env=env, capture_output=True, text=True, timeout=15)

    def test_only_what_changed_is_uploaded_signatures_first_the_database_last(self):
        m = self.machine([('a-1-1-any.pkg.tar.zst', 4), ('a-1-1-any.pkg.tar.zst.sig', 1), ('old-1-1-any.pkg.tar.zst', 9),
                          ('thor.db', 8), ('thor.db.sig', 3), ('thor.files', 5), ('thor.files.sig', 1)])
        result = self.publish(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((m.root / 'calls').read_text().splitlines(), [
            'upload b-2-1-any.pkg.tar.zst.sig b-2-1-any.pkg.tar.zst',
            'upload thor.db.sig',
            'upload thor.files.sig',
            'upload thor.db',
            'upload thor.files',
            'delete old-1-1-any.pkg.tar.zst',
        ])

    def test_a_changed_database_takes_its_signatures_though_they_are_the_same_size(self):
        m = self.machine([('a-1-1-any.pkg.tar.zst', 4), ('a-1-1-any.pkg.tar.zst.sig', 1), ('b-2-1-any.pkg.tar.zst', 3),
                          ('b-2-1-any.pkg.tar.zst.sig', 1), ('thor.db', 8), ('thor.db.sig', 4), ('thor.files', 5), ('thor.files.sig', 1)])
        result = self.publish(m)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((m.root / 'calls').read_text().splitlines(),
                         ['upload thor.db.sig', 'upload thor.files.sig', 'upload thor.db', 'upload thor.files'])

    def test_a_repository_lacking_a_package_of_ours_another_depends_on_is_not_published(self):
        packages = {name: depends for name, depends in self.PACKAGES.items() if name != 'turnip-devel'}
        m = self.machine([], packages)
        result = self.publish(m)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('lacks packages of ours that others depend on: turnip-devel', result.stdout)
        self.assertFalse((m.root / 'calls').exists(), 'nothing uploaded')

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_ours_standing_in_for_arch_linux_arms_and_older_than_theirs_is_taken_out_first(self):
        # (ffmpeg: packages/ffmpeg is Arch Linux ARM's PKGBUILD, PKGBUILD.alarm, with our patch.)
        for theirs, removed in [('2:9.0.2-4', True), ('2:9.0.2-3', False), (None, True)]:
            with self.subTest(theirs=theirs):
                m = self.machine([], {**self.PACKAGES, 'ffmpeg': ['glibc']}, {'ffmpeg': '2:9.0.2-3.1'})
                repo = m.root / 'cache/thor-vm/repo/thor'
                # (As repo-add leaves them: files, not links.)
                (repo / 'thor.db.tar.zst').unlink()
                for name in ['thor.db', 'thor.db.sig', 'thor.files', 'thor.files.sig']:
                    shutil.copy(repo / name, repo / name.replace('.db', '.db.tar.zst').replace('.files', '.files.tar.zst'))
                m.file('cache/thor-vm/repo/thor/ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst', 'ffmpeg')
                m.command('repo-remove', f'echo "repo-remove $*" >> {m.root}/calls')
                mirror = self.mirror(m, theirs)
                if theirs is None:
                    shutil.rmtree(m.root / 'alarm/alarm')
                result = self.publish(m, THOR_ALARM_MIRROR=mirror)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                calls = (m.root / 'calls').read_text().splitlines()
                if removed:
                    self.assertIn('repo-remove -q -s -k 6C4C5B7FB11D609B739FDAC30BB252FF8CA9B43F', calls[0])
                    self.assertTrue(calls[0].endswith(' ffmpeg'), calls)
                    self.assertTrue(calls[1].startswith('upload '), calls)
                    self.assertFalse((repo / 'ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst').exists())
                    self.assertIn('ffmpeg: ', result.stdout)
                else:
                    self.assertFalse(any(c.startswith('repo-remove') for c in calls), calls)
                    self.assertIn('ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst', calls[0].split())

    def only(self, released_versions, theirs='2:9.0.2-3'):
        """The repository here: PACKAGES and ffmpeg 2:9.0.2-3.1; the release's database: PACKAGES with
        RELEASED_VERSIONS (ffmpeg among them, or not); repo.sh publish --only ffmpeg."""
        packages = {**self.PACKAGES, 'ffmpeg': ['glibc']}
        m = self.machine([('a-1-1-any.pkg.tar.zst', 4), ('a-1-1-any.pkg.tar.zst.sig', 1), ('thor.db', 1)], packages, {'ffmpeg': '2:9.0.2-3.1'})
        for name in ['ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst', 'ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst.sig', 'ffmpeg-2_9.0.2-3.1.src.tar.gz']:
            m.file(f'cache/thor-vm/repo/thor/{name}', 'ffmpeg')
        if released_versions is not None:
            released = {name: depends for name, depends in packages.items() if name in released_versions}
            self.database(m.root / 'released.db', released, released_versions)
        return m, self.publish(m, '--only', 'ffmpeg', THOR_ALARM_MIRROR=self.mirror(m, theirs))

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_only_ffmpeg_differing_publishes_its_files_and_the_database_and_nothing_else(self):
        for released in [{'thor': '1-1', 'thor-system': '1-1', 'turnip-devel': '1-1', 'ffmpeg': '2:9.0.2-2.1'},
                         {'thor': '1-1', 'thor-system': '1-1', 'turnip-devel': '1-1'}]:
            with self.subTest(released=released):
                m, result = self.only(released)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                calls = (m.root / 'calls').read_text().splitlines()
                self.assertEqual(calls[0], 'upload ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst.sig ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst '
                                           'ffmpeg-2_9.0.2-3.1.src.tar.gz')
                self.assertEqual(calls[1:], ['upload thor.db.sig', 'upload thor.files.sig', 'upload thor.db', 'upload thor.files'])
                self.assertIn('ffmpeg-2_9.0.2-3.1-aarch64.pkg.tar.zst', (m.root / 'cache/thor-vm/repo/published').read_text().split())

    @unittest.skipUnless(shutil.which('vercmp'), 'no vercmp here')
    def test_only_is_refused_when_anything_else_differs_from_the_release(self):
        differs = 'not published: besides ffmpeg, the repository here differs from the release: '
        for released, said in [({'thor': '1-1', 'thor-system': '0-1', 'turnip-devel': '1-1', 'ffmpeg': '2:9.0.2-2.1'}, differs + 'thor-system: 0-1 -> 1-1'),
                               ({'thor': '1-1', 'thor-system': '1-1', 'ffmpeg': '2:9.0.2-2.1'}, differs + 'turnip-devel: none -> 1-1'),
                               (None, "not published: the release's database unreadable")]:
            with self.subTest(said=said):
                m, result = self.only(released)
                self.assertEqual(result.returncode, 3, result.stdout + result.stderr)
                self.assertIn(said, result.stdout)
                self.assertFalse((m.root / 'calls').exists(), 'nothing uploaded')


class SteamSetup(unittest.TestCase):
    """steam-setup's client install with stub downloads: taken as installed only once complete."""

    MANIFEST = '"bins_linuxarm64_linuxarm64"\n{\n\t"file"\t\t"bins.zip"\n\t"size"\t\t"1"\n\t"sha2"\t\t"SUM"\n}\n'

    def machine(self, manifest=MANIFEST):
        m = Machine()
        self.addCleanup(m.close)
        home = m.root / 'home'
        (home / '.local/share/Steam/steam-runtime-steamrt-arm64').mkdir(parents=True)
        client = m.root / 'bins.zip'
        with zipfile.ZipFile(client, 'w') as z:
            info = zipfile.ZipInfo('steamrtarm64/steam')
            info.external_attr = 0o100777 << 16
            z.writestr(info, '#!/bin/sh\necho ran >> "$HOME/runs"\n')
            z.writestr('steamrtarm64/steamui.so', 'ui')
            z.writestr('package\\steam_client_linuxarm64.manifest', 'manifest')
        digest = hashlib.sha256(client.read_bytes()).hexdigest()
        m.file('manifest', manifest.replace('SUM', digest))
        # curl: the manifest, or the client to the -o file.
        m.command('curl', f'''out=
while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift 2 ;; *) url=$1; shift ;; esac; done
case $url in
    *steam_client_*) cat {m.root}/manifest ;;
    *bins.zip) /usr/bin/cp {client} "$out" ;;
    *) exit 22 ;;
esac''')
        m.command('ldd')
        return m

    def setup(self, m, **env):
        script = REPO / 'packages/thor-session/root/usr/bin/steam-setup'
        return subprocess.run(['bash', script], env={**m.env, 'HOME': str(m.root / 'home'), **env}, capture_output=True, text=True, timeout=30)

    def test_a_setup_cut_short_is_not_taken_as_installed(self):
        # (Cut short as the zip is unpacked, after the client's own launcher; or as it is put in place.)
        cuts = {'unzip': '/usr/bin/unzip "$@"; exit 75', 'cp': 'case $* in *client/.*) exit 75 ;; esac; exec /usr/bin/cp "$@"'}
        for command, body in cuts.items():
            with self.subTest(cut=command):
                m = self.machine()
                m.command(command, body)
                result = self.setup(m)
                self.assertNotEqual(result.returncode, 0)
                steam = m.root / 'home/.local/share/Steam/steamrtarm64/steam'
                self.assertFalse(steam.exists() and os.access(steam, os.X_OK), 'a client cut short reads as installed')
                (m.root / 'bin' / command).unlink()
                result = self.setup(m)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertTrue(os.access(steam, os.X_OK))
                self.assertTrue((m.root / 'home/.local/share/Steam/package/steam_client_linuxarm64.manifest').exists())
                self.assertEqual((m.root / 'home/.local/share/Steam/package/beta').read_text(), 'publicbeta\n')
                self.assertEqual((m.root / 'home/runs').read_text(), 'ran\n')

    def test_the_x86_guest_is_set_up_through_pkexec_until_it_is(self):
        """With fex-guest installed and the client set up: the guest's helper through pkexec, until its
        check passes; a failure is setup's, said."""
        m = self.machine()
        client = m.root / 'home/.local/share/Steam/steamrtarm64/steam'
        client.parent.mkdir(parents=True)
        client.write_text('#!/bin/sh\n')
        client.chmod(0o755)
        m.file('usr/share/guestos/fex-mesa/graphics_provider.json', '{}')
        log = m.root / 'calls'
        m.file('usr/lib/thor/fex-guest-setup', f'''#!/bin/sh
case $1 in --check) test -e {m.root}/guest-ready ;; *) echo "guest $(id -u)" >> {log}; test ! -e {m.root}/offline && touch {m.root}/guest-ready ;; esac
''').chmod(0o755)
        m.command('pkexec', f'echo "pkexec $*" >> {log}; exec "$@"')
        source = (REPO / 'packages/thor-session/root/usr/bin/steam-setup').read_text()
        source = re.sub('/usr/lib/thor|/usr/share/guestos', lambda match: f'{m.root}{match.group()}', source)
        script = m.file('steam-setup', source)
        run = lambda *args: subprocess.run(['bash', script, *args], env={**m.env, 'HOME': str(m.root / 'home')},
                                           capture_output=True, text=True, timeout=30)
        m.file('offline')
        self.assertEqual(run('--check').returncode, 1)
        result = run()
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("the x86 guest isn't set up", result.stdout)
        (m.root / 'offline').unlink()
        result = run()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(run('--check').returncode, 0)
        result = run()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(log.read_text().splitlines(), [f'pkexec {m.root}/usr/lib/thor/fex-guest-setup', f'guest {os.getuid()}'] * 2)

    def test_a_manifest_without_the_binaries_says_so(self):
        m = self.machine(manifest='"other"\n{\n}\n')
        result = self.setup(m)
        self.assertEqual(result.returncode, 1)
        self.assertIn("manifest names no linuxarm64 binaries", result.stdout)


class SteamStart(unittest.TestCase):
    """/usr/bin/steam: a terminal only while setup is needed, and Steam started outside it."""

    def machine(self, set_up, setup_ok=True, icon=True, guest=True, guest_ok=True):
        """GUEST: the x86 guest set up from the start; GUEST_OK: setup sets it up."""
        m = Machine()
        self.addCleanup(m.close)
        home = m.root / 'home'
        ready = m.root / 'guest-ready'
        if guest:
            ready.write_text('')
        if icon:
            m.file('home/.local/share/icons/hicolor/256x256/apps/steam.png')
        client = home / '.local/share/Steam/steamrtarm64/steam'
        client.parent.mkdir(parents=True)
        log = m.root / 'calls'
        body = f'echo "client $*" >> {log}'
        if set_up:
            client.write_text(f'#!/bin/sh\n{body}\n')
            client.chmod(0o755)
        # foot runs its command (after --title TITLE) and returns its status, as foot does.
        m.command('foot', f'echo "foot $2" >> {log}; shift 2; "$@"; status=$?; echo "foot closed" >> {log}; exit $status')
        install = f"printf '#!/bin/sh\\n{body}\\n' > {client}; chmod +x {client}" if setup_ok else 'echo "no network"; exit 1'
        if guest_ok:
            install = f'touch {ready}; {install}'
        m.command('steam-setup', f'''case $1 in
    --check) [ -x {client} ] && [ -e {ready} ] ;;
    --links) ;;
    --icons) echo "icons" >> {log} ;;
    *) echo "setup" >> {log}; {install} ;;
esac''')
        return m

    def start(self, m):
        script = REPO / 'packages/thor-session/root/usr/bin/steam'
        result = subprocess.run(['bash', script, '-gamepadui', '-silent'], env={**m.env, 'HOME': str(m.root / 'home')},
                                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=15)
        log = m.root / 'calls'
        return result, log.read_text().splitlines() if log.exists() else []

    def test_a_steam_set_up_starts_without_a_terminal(self):
        result, calls = self.start(self.machine(set_up=True))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ['client -noverifyfiles -nobootstrapupdate -skipinitialbootstrap -norepairfiles -gamepadui -silent'])

    def test_setup_runs_in_a_terminal_that_closes_before_steam_starts(self):
        result, calls = self.start(self.machine(set_up=False))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ['foot Steam setup', 'setup', 'foot closed',
                                 'client -noverifyfiles -nobootstrapupdate -skipinitialbootstrap -norepairfiles -gamepadui -silent'])

    def test_a_failed_setup_starts_no_steam_and_says_so(self):
        result, calls = self.start(self.machine(set_up=False, setup_ok=False))
        self.assertEqual(result.returncode, 1)
        self.assertEqual(calls, ['foot Steam setup', 'setup', 'foot closed'])
        self.assertIn("steam: setup didn't finish", result.stderr)

    def test_a_guest_not_set_up_is_set_up_in_the_terminal_before_steam_starts(self):
        result, calls = self.start(self.machine(set_up=True, guest=False))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ['foot Steam setup', 'setup', 'foot closed',
                                 'client -noverifyfiles -nobootstrapupdate -skipinitialbootstrap -norepairfiles -gamepadui -silent'])
        self.assertEqual(result.stderr, '')

    def test_a_failed_guest_setup_still_starts_steam_and_says_so(self):
        result, calls = self.start(self.machine(set_up=True, guest=False, guest_ok=False))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[-1], 'client -noverifyfiles -nobootstrapupdate -skipinitialbootstrap -norepairfiles -gamepadui -silent')
        self.assertIn("steam: the x86 guest for FEX isn't set up", result.stderr)

    def test_a_missing_icon_is_fetched_behind_steam(self):
        result, calls = self.start(self.machine(set_up=True, icon=False))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(calls), ['client -noverifyfiles -nobootstrapupdate -skipinitialbootstrap -norepairfiles -gamepadui -silent',
                                         'icons'])


class SteamIcons(unittest.TestCase):
    def test_a_launcher_tarball_that_doesnt_match_valves_checksum_installs_no_icon(self):
        m = Machine()
        self.addCleanup(m.close)
        m.command('curl', 'while [ $# -gt 0 ]; do case $1 in -o) echo other > "$2"; shift 2 ;; *) shift ;; esac; done')
        script = REPO / 'packages/thor-session/root/usr/bin/steam-setup'
        result = subprocess.run(['bash', script, '--icons'], env={**m.env, 'HOME': str(m.root / 'home')}, capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 1)
        self.assertIn('checksum mismatch', result.stdout)
        self.assertFalse((m.root / 'home/.local/share/icons').exists())


class FexGuestSetup(unittest.TestCase):
    """fex-guest-setup with a stub download of Valve's deps package and a stub pacman owning fex-guest's
    files: the tree is taken as set up only when complete, and then holds pacman's files and the pinned
    version's, nothing else."""

    SCRIPT = REPO / 'packages/thor-system/root/usr/lib/thor/fex-guest-setup'
    ROOTS = ['/usr/share/guestos', '/var/lib/thor', '/var/cache/thor', '/run/lock']
    TREE = 'usr/share/guestos/fex-mesa'
    OURS = ['graphics_provider.json', 'usr/lib/libvulkan_freedreno.so', 'usr/lib32/libvulkan_freedreno.so']
    DEPS = {'usr/lib/libc.so.6': 'glibc', 'usr/lib/libdrm.so.2': 'libdrm', 'lib': '->usr/lib'}

    def machine(self):
        m = Machine()
        self.addCleanup(m.close)
        for path in self.OURS:
            m.file(f'{self.TREE}/{path}', 'ours')
        m.file('pacman-files', ''.join(f'{m.root}/{self.TREE}/{p}\n' for p in ['', 'usr/', 'usr/lib/', 'usr/lib32/', *self.OURS]))
        m.command('pacman', '\n'.join([
            'case "$*" in',
            '    "-Qq fex-guest") echo fex-guest ;;',
            f'    "-Qlq fex-guest") cat {m.root}/pacman-files ;;',
            '    "-Q fex-guest") echo "fex-guest 1-1" ;;',
            '    *) exit 1 ;;',
            'esac']))
        m.command('id', 'echo 0')
        # curl: the archive to -o, all of it ("full", resumed from the -o file's size with -C -), its
        # first half ("cut"), or something else ("other").
        m.file('curl-mode', 'full')
        archive = m.root / 'deps.pkg'
        m.command('curl', '\n'.join([
            'out= resume=',
            'while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift 2 ;; -C) resume=1; shift 2 ;; *) shift ;; esac; done',
            'from=0',
            '[ -z "$resume" ] || [ ! -f "$out" ] || from=$(stat -c %s "$out")',
            f'case $(cat {m.root}/curl-mode) in',
            f'    full) tail -c +$((from + 1)) {archive} >> "$out" ;;',
            f'    cut) head -c $(($(stat -c %s {archive}) / 2)) {archive} > "$out"; exit 18 ;;',
            '    other) echo other > "$out" ;;',
            'esac']))
        return m

    def archive(self, m, files):
        """Valve's package: FILES (path: text, or '->target' for a link) in its tree, and its .PKGINFO.
        Its checksum."""
        build = m.root / 'archive'
        shutil.rmtree(build, ignore_errors=True)
        (build / self.TREE).mkdir(parents=True)
        (build / '.PKGINFO').write_text('pkgname = deps\n')
        for path, text in files.items():
            target = build / self.TREE / path
            target.parent.mkdir(parents=True, exist_ok=True)
            if text.startswith('->'):
                target.symlink_to(text[2:])
            else:
                target.write_text(text)
        subprocess.run(['tar', '-I', 'zstd', '-cf', m.root / 'deps.pkg', '-C', build, '.PKGINFO', 'usr'], check=True)
        return hashlib.sha256((m.root / 'deps.pkg').read_bytes()).hexdigest()

    def setup(self, m, *args, sha='0' * 64, version='20260820-4'):
        """The helper pinned to VERSION and SHA, its folders in the machine's root."""
        source = re.sub(r'(?m)^SHA256=\w+$', f'SHA256={sha}', self.SCRIPT.read_text())
        source = re.sub(r'(?m)^VERSION=\S+$', f'VERSION={version}', source)
        source = re.sub('|'.join(re.escape(root) for root in self.ROOTS), lambda match: f'{m.root}{match.group()}', source)
        script = m.file('script', source)
        return subprocess.run(['bash', script, *args], env=m.env, capture_output=True, text=True, timeout=15)

    def files(self, m):
        tree = m.root / self.TREE
        return sorted(str(p.relative_to(tree)) for p in tree.rglob('*') if p.is_symlink() or not p.is_dir())

    def downloads(self, m):
        return list((m.root / 'var/cache/thor/fex-guest').iterdir())

    def test_a_download_that_doesnt_match_the_pin_changes_nothing(self):
        m = self.machine()
        sha = self.archive(m, self.DEPS)
        m.file('curl-mode', 'other')
        result = self.setup(m, sha=sha)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('checksum mismatch', result.stdout)
        self.assertEqual(self.files(m), sorted(self.OURS))
        self.assertEqual(self.downloads(m), [], 'the wrong download is kept')
        self.assertEqual(self.setup(m, '--check', sha=sha).returncode, 1)

    def test_a_cut_download_is_not_taken_as_set_up_and_the_next_try_finishes_it(self):
        m = self.machine()
        sha = self.archive(m, self.DEPS)
        m.file('curl-mode', 'cut')
        result = self.setup(m, sha=sha)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('resumed at the next try', result.stdout)
        self.assertEqual(self.files(m), sorted(self.OURS))
        self.assertEqual(self.setup(m, '--check', sha=sha).returncode, 1)
        m.file('curl-mode', 'full')
        result = self.setup(m, sha=sha)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.files(m), sorted([*self.OURS, *self.DEPS]))
        self.assertTrue((m.root / self.TREE / 'lib').is_symlink())
        self.assertEqual(self.downloads(m), [], 'the download is kept once unpacked')
        check = self.setup(m, '--check', sha=sha)
        self.assertEqual((check.returncode, check.stdout), (0, "set up: Valve's deps 20260820-4\n"))

    def test_an_unpacking_cut_short_is_not_taken_as_set_up(self):
        m = self.machine()
        sha = self.archive(m, self.DEPS)
        self.assertEqual(self.setup(m, sha=sha).returncode, 0)
        # (A later run, of the same version, whose tar is killed as it unpacks.)
        m.command('tar', 'case "$*" in *" -xf "*) exit 137 ;; esac; exec /usr/bin/tar "$@"')
        self.assertNotEqual(self.setup(m, sha=sha).returncode, 0)
        self.assertEqual(self.setup(m, '--check', sha=sha).returncode, 1)

    def test_a_stamp_of_another_version_fails_the_check(self):
        m = self.machine()
        sha = self.archive(m, self.DEPS)
        self.assertEqual(self.setup(m, sha=sha).returncode, 0)
        self.assertEqual(self.setup(m, '--check', sha=sha).returncode, 0)
        check = self.setup(m, '--check', sha=sha, version='20270101-1')
        self.assertEqual(check.returncode, 1)
        self.assertIn('not set up', check.stdout)

    def test_a_new_pin_keeps_its_files_and_pacmans_and_removes_the_rest(self):
        """The older version's files go, and so do files put in the tree by hand (Valve's own x86 Mesa,
        unpacked there before fex-guest), with the folders they leave empty."""
        m = self.machine()
        old = self.archive(m, {**self.DEPS, 'usr/lib/libold.so': 'old', 'usr/share/old/data': 'old'})
        self.assertEqual(self.setup(m, sha=old).returncode, 0)
        m.file(f'{self.TREE}/usr/lib/libgallium-26.3.0-devel.so', 'by hand')
        m.file(f'{self.TREE}/usr/bin/computerator', 'by hand')
        new = self.archive(m, {**self.DEPS, 'usr/lib/libnew.so': 'new'})
        result = self.setup(m, sha=new, version='20270101-1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.files(m), sorted([*self.OURS, *self.DEPS, 'usr/lib/libnew.so']))
        for folder in ['usr/share/old', 'usr/bin']:
            self.assertFalse((m.root / self.TREE / folder).exists(), folder)
        self.assertIn('removed 4 files', result.stdout)
        self.assertEqual(self.setup(m, '--check', sha=new, version='20270101-1').returncode, 0)

    def test_remove_leaves_only_pacmans_files(self):
        m = self.machine()
        sha = self.archive(m, self.DEPS)
        self.assertEqual(self.setup(m, sha=sha).returncode, 0)
        result = self.setup(m, '--remove', sha=sha)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.files(m), sorted(self.OURS))
        self.assertEqual((m.root / self.TREE / 'graphics_provider.json').read_text(), 'ours')
        self.assertEqual(self.setup(m, '--check', sha=sha).returncode, 1)

    def test_the_pin_is_the_version_fex_guest_is_checked_against(self):
        script = self.SCRIPT.read_text()
        version = re.search(r'(?m)^VERSION=(\S+)$', script).group(1)
        sha = re.search(r'(?m)^SHA256=(\w+)$', script).group(1)
        pkgbuild = (REPO / 'packages/turnip-devel/PKGBUILD').read_text()
        self.assertIn(f'\n_deps=deckard-mesa-linux-deps-x86_64-{version}-aarch64.pkg.tar.zst\n', pkgbuild)
        sums = re.search(r'(?ms)^sha256sums=\((.*?)\)', pkgbuild).group(1).split()
        self.assertEqual(sums[1], sha)


class Workflow(unittest.TestCase):
    def test_the_workflow_has_a_read_only_token_and_actions_pinned_by_commit(self):
        """A compromised action, or a tag moved under it, would otherwise run with a token that can change
        the release the packages are published on."""
        text = (REPO / '.github/workflows/check.yml').read_text()
        self.assertRegex(text, r'(?m)^permissions:\n  contents: read$')
        uses = re.findall(r'(?m)^\s*-?\s*uses:\s*(\S+)', text)
        self.assertGreater(len(uses), 0)
        for action in uses:
            with self.subTest(action=action):
                self.assertRegex(action, r'@[0-9a-f]{40}$')


class SensorsSandbox(unittest.TestCase):
    @unittest.skipUnless(shutil.which('systemd-analyze'), 'no systemd-analyze here')
    def test_hexagonrpcd_runs_sandboxed(self):
        """hexagonrpcd writes files for a remote processor: it may write only its state folder."""
        for unit in ['thor-sensors.service', 'thor-sensors-root.service']:
            with self.subTest(unit=unit):
                path = REPO / 'packages/thor-sensors' / unit
                result = subprocess.run(['systemd-analyze', 'security', '--offline=yes', '--no-pager', path], capture_output=True, text=True)
                level = re.search(r'Overall exposure level for \S+: ([0-9.]+)', result.stdout)
                self.assertIsNotNone(level, result.stdout[-500:] + result.stderr)
                self.assertLessEqual(float(level.group(1)), 8.0, result.stdout[-2000:])
                for setting in ['ProtectSystem=strict', 'StateDirectory=thor-sensors', 'ProtectHome=yes', 'NoNewPrivileges=yes']:
                    self.assertIn(f'\n{setting}\n', path.read_text())


class AndroidRunner(unittest.TestCase):
    """The Android runner's script and its clipboard stand-in, with stub Waydroid, adb and ClamShell."""

    SCRIPT = REPO / 'clamshell/android/clamshell-android'

    def machine(self):
        m = Machine()
        self.addCleanup(m.close)
        log = m.root / 'adb.log'
        m.command('waydroid', "printf 'Session:\tRUNNING\nIP address:\t192.0.2.1\n'")
        m.command('adb', f'echo "$*" >> {log}\ncase "$*" in *getprop*) echo 1 ;; esac')
        m.command('ss', "echo 'LISTEN 0 4096 127.0.0.1:5039 0.0.0.0:*'")
        for name in ['busctl', 'systemd-run']:
            m.command(name)
        return m, log

    def android(self, m, *args):
        env = {**m.env, 'XDG_RUNTIME_DIR': str(m.root), 'WAYLAND_DISPLAY': 'wayland-1'}
        return subprocess.run(['sh', self.SCRIPT, *args], env=env, capture_output=True, text=True, timeout=15)

    def test_only_a_packages_name_reaches_androids_shell(self):
        m, log = self.machine()
        for name in ['waydroid.x;reboot', 'waydroid.a b', 'waydroid.$(id)', 'waydroid.']:
            ran = self.android(m, '--stop', name)
            self.assertEqual(ran.returncode, 2, (name, ran.stderr))
        self.assertFalse(log.exists(), 'adb never ran')
        ran = self.android(m, '--stop', 'waydroid.org.example_app')
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertIn('am force-stop org.example_app', log.read_text())

    def test_the_clipboard_stand_in_never_raises(self):
        spec = importlib.util.spec_from_file_location('pyclip', REPO / 'clamshell/android/pyclip.py')
        pyclip = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(pyclip)
        m, _ = self.machine()
        m.command('hung', 'exec sleep 5')
        pyclip._TIMEOUT = 0.2
        for program in [str(m.root / 'bin/hung'), str(m.root / 'missing')]:
            pyclip._CLAMSHELL = program
            pyclip.copy('text')
            self.assertEqual(pyclip.paste(), '')
            self.assertEqual(pyclip.paste(text=False), b'')


if __name__ == '__main__':
    unittest.main()
