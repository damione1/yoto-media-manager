#!/usr/bin/env python3
"""Build signed update archives or assemble a manifest from platform metadata.

The dedicated private key is accepted only from the process environment and
written to a private temporary file, never printed or retained in artifacts.
"""
import argparse, base64, json, os, pathlib, subprocess, sys, tarfile, tempfile, zipfile
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from distribution_utils import app_version
ROOT = pathlib.Path(__file__).resolve().parents[1]
APP_NAME = 'Spool'
# Releases installed as YotoMediaManager read 'latest.json' at the former repository URL and
# accept only archives under their own name, signed with this label. Each release also
# publishes that format, holding the same application, so they keep updating.
CHANNELS = {'spool-latest.json': (APP_NAME, 'damione1/spool', ''), 'latest.json': ('YotoMediaManager', 'damione1/yoto-media-manager', '-legacy')}
SIGNATURE_LABEL = 'YotoMediaManager'
PLATFORMS = {'aarch64-apple-darwin': ('darwin-aarch64', 'tar.gz'), 'x86_64-apple-darwin': ('darwin-x86_64', 'tar.gz'), 'x86_64-pc-windows-msvc': ('windows-x86_64', 'zip')}
def version():
    current = app_version()
    if current is None: raise SystemExit('Update archives require YOTO_APP_VERSION from the release tag')
    return current
def build(target):
    platform, extension = PLATFORMS[target]
    current = version()
    output = ROOT / 'dist' / target
    output.mkdir(parents=True, exist_ok=True)
    application = output / f'{APP_NAME}.app'
    if extension == 'tar.gz' and not application.is_dir(): raise SystemExit(f'Missing signed, notarized {APP_NAME}.app')
    private_b64 = os.environ.get('YOTO_UPDATER_PRIVATE_KEY')
    if not private_b64: raise SystemExit('Missing required secret: YOTO_UPDATER_PRIVATE_KEY')
    for name, repository, suffix in CHANNELS.values():
        archive = output / f'{name}-{current}-{platform}.{extension}'
        if extension == 'tar.gz':
            with tarfile.open(archive, 'w:gz', dereference=False) as writer:
                writer.add(application, arcname=f'{name}.app')
        else:
            with zipfile.ZipFile(archive, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=6) as writer:
                binaries = ROOT / 'target' / target / 'release'
                for binary in ['yoto-desktop.exe', 'yoto-mcp.exe']:
                    writer.write(binaries / binary, f'{name}/{binary}')
                tools = ROOT / 'tools' / target
                for path in sorted(tools.rglob('*')):
                    if path.is_file(): writer.write(path, f'{name}/tools/' + path.relative_to(tools).as_posix())
                writer.write(ROOT / 'distribution' / 'THIRD-PARTY-NOTICES.md', f'{name}/THIRD-PARTY-NOTICES.md')
                writer.write(ROOT / 'LICENSE', f'{name}/LICENSE')
        signature = archive.with_name(archive.name + '.minisig')
        with tempfile.TemporaryDirectory(prefix='yoto-updater-signing-') as temporary:
            key = pathlib.Path(temporary) / 'private.key'
            descriptor = os.open(key, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
            with os.fdopen(descriptor, 'wb') as writer: writer.write(base64.b64decode(private_b64, validate=True))
            subprocess.run(['minisign', '-S', '-s', str(key), '-m', str(archive), '-x', str(signature), '-t', f'{SIGNATURE_LABEL} {archive.name}'], check=True)
            subprocess.run(['minisign', '-V', '-p', str(ROOT / 'distribution/updater.pub'), '-m', str(archive), '-x', str(signature)], check=True)
        metadata = {'version': current, 'platform': platform, 'url': f'https://github.com/{repository}/releases/download/v{current}/{archive.name}', 'signature': base64.b64encode(signature.read_bytes()).decode('ascii'), 'size': archive.stat().st_size}
        (output / (platform + suffix + '.json')).write_text(json.dumps(metadata, indent=2) + '\n')
def assemble(folder):
    current = version()
    manifests = {}
    for manifest, (name, repository, suffix) in CHANNELS.items():
        platforms = {}
        for platform, extension in PLATFORMS.values():
            metadata = json.loads((folder / (platform + suffix + '.json')).read_text())
            if metadata.pop('version') != current or metadata.pop('platform') != platform: raise SystemExit('Mismatched release metadata')
            filename = f'{name}-{current}-{platform}.{extension}'
            archive = folder / filename
            if metadata['url'] != f'https://github.com/{repository}/releases/download/v{current}/{filename}' or metadata['size'] != archive.stat().st_size: raise SystemExit('Mismatched release artifact')
            signature = archive.with_name(archive.name + '.minisig')
            if base64.b64encode(signature.read_bytes()).decode('ascii') != metadata['signature']: raise SystemExit('Mismatched release signature')
            subprocess.run(['minisign', '-V', '-p', str(ROOT / 'distribution/updater.pub'), '-m', str(archive), '-x', str(signature)], check=True)
            trusted = signature.read_text().splitlines()[2]
            if trusted != f'trusted comment: {SIGNATURE_LABEL} {filename}': raise SystemExit('Mismatched signed release identity')
            platforms[platform] = metadata
        manifests[manifest] = {'version': current, 'notes': 'Discover what is new in the release notes on GitHub.', 'platforms': platforms}
    # Written only once every channel verified, so a failure leaves no partial manifest.
    for manifest, content in manifests.items():
        (folder / manifest).write_text(json.dumps(content, indent=2) + '\n')
if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    choice = parser.add_mutually_exclusive_group(required=True)
    choice.add_argument('--target', choices=PLATFORMS)
    choice.add_argument('--assemble', type=pathlib.Path)
    args = parser.parse_args()
    build(args.target) if args.target else assemble(args.assemble)