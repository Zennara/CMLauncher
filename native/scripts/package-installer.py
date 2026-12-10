"""Build per-user CMLauncher setup files from a complete native package."""
import argparse
import base64
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

from audit_artwork import audit


def desktop_argument(value):
    quoted = '"' + ''.join(('\\' if c in '"`$\\' else '') + ('%' if c == '%' else '') + c for c in value) + '"'
    return quoted.replace('\\', '\\\\').replace('\n', '\\n').replace('\r', '\\r').replace('\t', '\\t')


def nsis_string(value):
    if '\n' in value or '\r' in value:
        raise ValueError('A setup path contains a newline.')
    return value.replace('$', '$$').replace('"', '$\\"')


def windows(package, destination, version, makensis, validation, bootstrap):
    target = destination / ('CMLauncher-Online-Setup-windows-x64.exe' if bootstrap else 'CMLauncher-Setup-windows-x64.exe')
    script = Path(__file__).with_name('installer-windows.nsi').resolve()
    icon = script.parents[1] / 'crates/launcher-app/assets/cmlauncher.ico'
    compiler = makensis or shutil.which('makensis')
    if not compiler and os.name == 'nt':
        compiler = next((str(Path(os.environ.get(key, '')) / 'NSIS/makensis.exe')
                         for key in ['ProgramFiles(x86)', 'ProgramFiles']
                         if (Path(os.environ.get(key, '')) / 'NSIS/makensis.exe').is_file()), None)
    if not compiler:
        raise ValueError('Install NSIS to build the Windows installer, or pass --makensis PATH.')
    with tempfile.TemporaryDirectory(dir=destination) as work:
        work = Path(work)
        directories = {path.parent.relative_to(package) for path in package.rglob('*') if path.is_file()}
        directories.update(parent for directory in list(directories) for parent in directory.parents)
        cleanup = work / 'empty-dirs.nsh'
        cleanup.write_text('\n'.join('RMDir "$INSTDIR' + ('\\' + nsis_string(path.as_posix().replace('/', '\\')) if path.parts else '') + '"'
                                    for path in sorted(directories, key=lambda p: len(p.parts), reverse=True)) + '\n', encoding='utf-8')
        output = work / target.name
        values = {'PACKAGE': str(package), 'OUTPUT': str(output), 'ICON': str(icon), 'EMPTY_DIRS': str(cleanup), 'VERSION': version}
        if bootstrap:
            values['ONLINE'] = '1'
        if validation:
            values.update(PRODUCT_ID='CMLauncherInstallerValidation', APP_TITLE='CMLauncher Installer Validation')
        prefix = '/D' if os.name == 'nt' else '-D'
        args = [str(compiler)] + [prefix + name + '=' + nsis_string(value) for name, value in values.items()] + [str(script)]
        subprocess.run(args, check=True)
        os.link(output, target)
    return target


def linux(package, destination, version, bootstrap):
    target = destination / ('CMLauncher-Online-Install-linux-x64.desktop' if bootstrap else 'CMLauncher-Install-linux-x64.desktop')
    with tempfile.TemporaryDirectory(dir=destination) as work:
        work = Path(work)
        archive = work / 'package.tar.gz'
        with tarfile.open(archive, 'w:gz', compresslevel=6) as out:
            for file in ([package / 'cmlauncher'] if bootstrap else sorted(package.rglob('*'))):
                if file.is_file():
                    out.add(file, arcname=file.relative_to(package).as_posix(), recursive=False)
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        # %k supplies the downloaded launcher's path. gio also handles desktop environments
        # that provide it as a file URI. The payload is local and needs no download service.
        script = '''set -eu
work=$(mktemp -d "${TMPDIR:-/tmp}/cmlauncher-setup.XXXXXX")
trap 'rm -rf -- "$work"' EXIT HUP INT TERM
fail() {
    message="CMLauncher setup could not start. $1"
    if command -v kdialog >/dev/null 2>&1; then kdialog --error "$message"
    elif command -v zenity >/dev/null 2>&1; then zenity --error --text="$message"
    else printf '%s\\n' "$message" >&2; fi
    exit 1
}
if [ "$(uname -m)" != x86_64 ]; then fail 'This installer requires an x86-64 Linux system.'; fi
case "$1" in file://*) gio cat "$1" ;; *) cat -- "$1" ;; esac |
    awk '/^#CMLAUNCHER_PAYLOAD$/{payload=1;next} payload{sub(/^#/, "");print}' |
    base64 -d > "$work/package.tar.gz" || fail 'The setup file is incomplete. Download it again.'
printf '%s  %s\\n' CHECKSUM "$work/package.tar.gz" | sha256sum -c - >/dev/null || fail 'The setup file is damaged. Download it again.'
mkdir "$work/package"
tar -xzf "$work/package.tar.gz" -C "$work/package" || fail 'The setup package could not be extracted.'
chmod +x "$work/package/cmlauncher" "$work/package/steam-helper/SteamHelper"
"$work/package/cmlauncher" --install-from "$work/package" > "$work/setup.log" 2>&1 || fail "$(cat "$work/setup.log")"
'''.replace('CHECKSUM', checksum)
        if bootstrap:
            script = script.replace('chmod +x "$work/package/cmlauncher" "$work/package/steam-helper/SteamHelper"',
                                    'chmod +x "$work/package/cmlauncher"')
            script = script.replace('--install-from "$work/package"', '--setup-online')
        # Keep the multiline shell program inside one Desktop Entry argument.
        script = 'eval "$(printf %s ' + "'" + base64.b64encode(script.encode()).decode() + "'" + ' | base64 -d)"'
        output = work / target.name
        with output.open('w', encoding='utf-8', newline='\n') as out:
            out.write('[Desktop Entry]\nVersion=1.0\nType=Application\nName=Install CMLauncher\nComment=Install CMLauncher and its Steam shortcut\n')
            out.write('Exec=/bin/sh -c ' + desktop_argument(script) + ' cmlauncher-setup %k\n')
            out.write('Icon=system-software-install\nTerminal=false\nCategories=Game;\nX-CMLauncher-Version=' + version + '\n')
            out.write('#CMLAUNCHER_PAYLOAD\n')
            with archive.open('rb') as payload:
                while chunk := payload.read(72):
                    out.write('#' + base64.b64encode(chunk).decode('ascii') + '\n')
        output.chmod(0o755)
        os.link(output, target)
    return target


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('package', type=Path)
    parser.add_argument('platform', choices=['windows-x64', 'linux-x64'])
    parser.add_argument('destination', type=Path)
    parser.add_argument('--makensis', type=Path)
    parser.add_argument('--validation', action='store_true', help='Use isolated Windows registration names for installer tests.')
    parser.add_argument('--bootstrap', action='store_true', help='Build an online installer that downloads a published release at setup time.')
    args = parser.parse_args()
    package = args.package.resolve(strict=True)
    destination = args.destination.resolve()
    if destination == package or destination.is_relative_to(package):
        parser.error('Installer output must be outside the native package.')
    audit(package)
    suffix = '.exe' if args.platform == 'windows-x64' else ''
    launcher = package / ('cmlauncher' + suffix)
    helper = package / 'steam-helper' / ('SteamHelper' + suffix)
    if not launcher.is_file() or not helper.is_file():
        parser.error('The native package does not match the requested platform.')
    version = subprocess.check_output([str(launcher), '--cmlauncher-full-version'], text=True, timeout=30).strip()
    base = (Path(__file__).resolve().parents[1] / 'VERSION').read_text().strip()
    if version.split('+', 1)[0] != base or any(character.isspace() for character in version):
        parser.error('The packaged launcher version does not match native/VERSION.')
    destination.mkdir(parents=True, exist_ok=True)
    if args.platform == 'windows-x64':
        target = windows(package, destination, version, args.makensis, args.validation, args.bootstrap)
    else:
        target = linux(package, destination, version, args.bootstrap)
    digest = hashlib.sha256(target.read_bytes()).hexdigest()
    target.with_name(target.name + '.sha256').write_text(f'{digest}  {target.name}\n', encoding='ascii')
    print(f'Built {target}')


if __name__ == '__main__':
    main()
