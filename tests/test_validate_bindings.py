import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class BindingDeclarationTests(unittest.TestCase):
    def test_assignment_does_not_replace_missing_declaration(self):
        script = Path(__file__).resolve().parent.parent / 'tools' / 'python' / 'validate_bindings.py'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            undefined = root / 'undefined.txt'
            bindings = root / 'bindings.inc'
            undefined.write_text('         U __imp_CloseHandle\n')
            bindings.write_text("__imp_CloseHandle := GetProcAddress(Module, 'CloseHandle');\n")
            result = subprocess.run([sys.executable, script, undefined, bindings],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn('missing=1', result.stdout)


if __name__ == '__main__':
    unittest.main()
