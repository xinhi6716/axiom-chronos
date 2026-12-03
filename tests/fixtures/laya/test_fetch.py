import base64
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / 'tools/laya/fetch.py'
spec = importlib.util.spec_from_file_location('laya_fetch', SCRIPT)
fetch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fetch)


class FetchTests(unittest.TestCase):
    def test_sha256_known_vector(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'test.txt'
            path.write_bytes(b'abc')
            self.assertEqual(fetch.sha256_file(path),
                             'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad')

    def test_record_and_refuse_tamper(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'test.txt'
            path.write_bytes(b'abc')
            entry = {'url': 'https://example.test/test.txt', 'revision': 'v1', 'sha256': None, 'size': None}
            digest = fetch.verify_or_record(path, entry)
            self.assertEqual(entry['sha256'], digest)
            self.assertEqual(entry['size'], 3)
            path.write_bytes(b'abd')
            with self.assertRaisesRegex(ValueError, 'test.txt'):
                fetch.verify_or_record(path, entry)
            self.assertEqual(entry['sha256'], digest)

    def test_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            fetch.write_manifest(tmp, 'rev', 'fused', 'source', {'z': '2', 'a': '1'})
            text = (Path(tmp) / 'axiom-laya.json').read_text(encoding='utf-8')
            value = json.loads(text)
            self.assertEqual(value, {'format': 1, 'model_version': 'rev', 'layout': 'fused',
                                     'source': 'source', 'revision': 'rev', 'files': {'a': '1', 'z': '2'}})
            self.assertEqual(text, json.dumps(value, indent=2, sort_keys=True) + '\n')

    def test_model_api_resolves_commit_and_onnx_layout(self):
        revision = 'a' * 40
        response = json.dumps({'sha': revision, 'siblings': [
            {'rfilename': name} for name in ('onnx/model.onnx', 'onnx/model.onnx.data',
                                               'tokenizer/tokenizer.json', 'rl_agent_config.json')]}).encode()
        model = {}
        with patch.object(fetch.urllib.request, 'urlopen', return_value=io.BytesIO(response)):
            fetch.discover_model(model)
        self.assertEqual(model['revision'], revision)
        self.assertEqual(model['layout'], 'fused')
        self.assertEqual(set(model['files']), {'model.onnx', 'model.onnx.data',
                                                'tokenizer/tokenizer.json', 'rl_agent_config.json'})
        self.assertTrue(all('/resolve/' + revision + '/' in pin['url'] for pin in model['files'].values()))

    def test_help_and_pins(self):
        result = subprocess.run([sys.executable, str(SCRIPT), '--help'], capture_output=True)
        self.assertEqual(result.returncode, 0)
        pins = json.loads((SCRIPT.parent / 'pins.json').read_text(encoding='utf-8'))
        self.assertIn('runtime', pins)
        self.assertIn('model', pins)


class RuntimeFetchTests(unittest.TestCase):
    DLL = 'onnxruntime.dll'
    SO = 'libonnxruntime.so'

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.destination = root / 'dest'
        self.pin_path = root / 'pins.json'
        self.archive = root / 'source.nupkg'
        self.make_package()

    def make_package(self, include_linux=True):
        with zipfile.ZipFile(self.archive, 'w') as z:
            z.writestr(f'runtimes/win-x64/native/{self.DLL}', b'windows')
            if include_linux:
                z.writestr(f'runtimes/linux-x64/native/{self.SO}', b'linux')
            z.writestr(f'runtimes/linux-arm64/native/{self.SO}', b'wrong arch')
        package = self.archive.read_bytes()
        self.entry = {'url': 'https://example.test/runtime.nupkg', 'revision': 'v1',
                      'sha512': base64.b64encode(hashlib.sha512(package).digest()).decode('ascii'),
                      'size': len(package)}
        self.files = {'win-x64': {self.DLL: {'size': len(b'windows')}},
                      'linux-x64': {self.SO: {'size': len(b'linux')}}}

    def run_fetch(self, system, machine):
        self.pins = {'runtime': {'archives': {'win-x64': self.entry, 'linux-x64': self.entry},
                                 'files': self.files}, 'model': {}}
        self.pin_path.write_text(json.dumps(self.pins), encoding='utf-8')
        with (
            patch.object(fetch, 'PINS', self.pin_path),
            patch.object(fetch.platform, 'system', return_value=system),
            patch.object(fetch.platform, 'machine', return_value=machine),
            patch.object(fetch, 'download', side_effect=lambda url, path: path.write_bytes(self.archive.read_bytes())),
            patch.object(fetch.sys, 'stderr', new_callable=io.StringIO) as stderr,
        ):
            code = fetch.main(['--runtime', '--dest', str(self.destination)])
        self.assertEqual(list(self.destination.glob('.fetch-*')), [])
        return code, stderr.getvalue()

    def test_extracts_both_platforms(self):
        for system, machine, name, content in (
            ('Windows', 'AMD64', self.DLL, b'windows'),
            ('Linux', 'x86_64', self.SO, b'linux'),
        ):
            with self.subTest(system=system):
                code, error = self.run_fetch(system, machine)
                self.assertEqual(code, 0, error)
                runtime = self.destination / 'runtime'
                self.assertEqual(list(runtime.iterdir()), [runtime / name])
                self.assertEqual((runtime / name).read_bytes(), content)
                self.assertEqual(json.loads(self.pin_path.read_text(encoding='utf-8')), self.pins)

    def assert_rejects_package_before_extraction(self, message):
        runtime = self.destination / 'runtime'
        runtime.mkdir(parents=True)
        installed = runtime / self.DLL
        installed.write_bytes(b'existing')
        with patch.object(fetch.zipfile, 'ZipFile', wraps=zipfile.ZipFile) as archive:
            code, error = self.run_fetch('Windows', 'AMD64')
        self.assertEqual(code, 1, error)
        self.assertIn(message, error)
        archive.assert_not_called()
        self.assertEqual(list(runtime.iterdir()), [installed])
        self.assertEqual(installed.read_bytes(), b'existing')

    def test_rejects_package_sha512_mismatch(self):
        self.entry['sha512'] = base64.b64encode(hashlib.sha512(b'tampered').digest()).decode('ascii')
        self.assert_rejects_package_before_extraction('SHA512 mismatch')

    def test_rejects_package_size_mismatch(self):
        self.entry['size'] += 1
        self.assert_rejects_package_before_extraction('package size mismatch')

    def test_rejects_library_size_mismatch(self):
        self.files['win-x64'][self.DLL]['size'] += 1
        code, error = self.run_fetch('Windows', 'AMD64')
        self.assertEqual(code, 1, error)
        self.assertIn(f'{self.DLL}: size mismatch', error)
        self.assertFalse((self.destination / 'runtime').exists())

    def test_rejects_package_missing_library_for_selected_arch(self):
        self.make_package(include_linux=False)
        code, error = self.run_fetch('Linux', 'x86_64')
        self.assertEqual(code, 1, error)
        self.assertIn(f'missing runtimes/linux-x64/native/{self.SO}', error)
        self.assertFalse((self.destination / 'runtime').exists())


if __name__ == '__main__':
    unittest.main()
