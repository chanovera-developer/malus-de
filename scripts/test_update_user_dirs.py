import tempfile
import unittest
from pathlib import Path

from update_user_dirs import resolve_language, update_user_dirs


class UpdateUserDirsTests(unittest.TestCase):
    def test_renames_default_directory_and_preserves_contents(self):
        with tempfile.TemporaryDirectory() as temp_dir:
            home = Path(temp_dir)
            config = home / ".config/malus-de/user-dirs.dirs"
            config.parent.mkdir(parents=True)
            config.write_text('XDG_DOWNLOAD_DIR="$HOME/Downloads"\n', encoding="utf-8")
            (home / "Downloads").mkdir()
            (home / "Downloads/file.txt").write_text("data", encoding="utf-8")

            update_user_dirs(config, home, "es")

            self.assertTrue((home / "Descargas/file.txt").is_file())
            self.assertIn('XDG_DOWNLOAD_DIR="$HOME/Descargas"', config.read_text())

            update_user_dirs(config, home, "en")

            self.assertTrue((home / "Downloads/file.txt").is_file())
            self.assertIn('XDG_DOWNLOAD_DIR="$HOME/Downloads"', config.read_text())

    def test_preserves_custom_directory_and_conflicting_destination(self):
        with tempfile.TemporaryDirectory() as temp_dir:
            home = Path(temp_dir)
            config = home / ".config/malus-de/user-dirs.dirs"
            config.parent.mkdir(parents=True)
            custom = home / "Mis archivos"
            custom.mkdir()
            target = home / "Documentos"
            target.mkdir()
            source = home / "Desktop"
            source.mkdir()
            (source / "keep.txt").write_text("source", encoding="utf-8")
            desktop_target = home / "Escritorio"
            desktop_target.mkdir()
            (desktop_target / "keep.txt").write_text("destination", encoding="utf-8")
            config.write_text(
                'XDG_DOCUMENTS_DIR="$HOME/Mis archivos"\n'
                'XDG_DESKTOP_DIR="$HOME/Desktop"\n',
                encoding="utf-8",
            )

            update_user_dirs(config, home, "es")

            content = config.read_text(encoding="utf-8")
            self.assertIn('XDG_DOCUMENTS_DIR="$HOME/Mis archivos"', content)
            self.assertIn('XDG_DESKTOP_DIR="$HOME/Desktop"', content)
            self.assertEqual((source / "keep.txt").read_text(), "source")
            self.assertEqual((desktop_target / "keep.txt").read_text(), "destination")
            self.assertTrue(target.is_dir())

    def test_resolves_system_language_from_locale_environment(self):
        self.assertEqual(resolve_language("system", {"LANG": "es_MX.UTF-8"}), "es")
        self.assertEqual(resolve_language("system", {"LANG": "en_US.UTF-8"}), "en")


if __name__ == "__main__":
    unittest.main()
