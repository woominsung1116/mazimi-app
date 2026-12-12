"""Offline regression checks for public material, change reports and links."""
import json
from pathlib import Path
import tempfile
import unittest
import uuid
import zipfile

import benefit_wiki as wiki


class WikiTest(unittest.TestCase):
    def test_public_projection(self):
        sql = wiki.snapshot_sql()
        self.assertIn("FROM current_programs", sql)
        self.assertNotIn("/*available*/", sql)
        self.assertNotIn("$1", sql)
        self.assertNotIn("raw_payload", sql)
        self.assertNotIn("user_profiles", sql)

    def test_refresh(self):
        with tempfile.TemporaryDirectory() as tmp:
            src, dest = Path(tmp)/"sample.jsonl", Path(tmp)/"catalogue.zip"
            first, second = str(uuid.uuid4()), str(uuid.uuid4())
            row = {"id": first, "title": "[test](bad) <script>", "source": "manual",
                   "relations": {"region": ["busan"], "type": "scholarship"}}
            src.write_text(wiki.encode(row)+"\n"+wiki.encode(dict(row, id=second)))
            wiki.build(src, dest)
            with zipfile.ZipFile(dest) as z:
                page = z.read(f"benefits/{first}.md").decode()
                self.assertNotIn("[test](bad)", page)
                self.assertNotIn("<script>", page)
                self.assertIn("../concepts/", page)
                self.assertEqual(json.loads(z.read("lint.json"))["edges"], 4)
            src.write_text(wiki.encode(dict(row, title="changed")))
            wiki.build(src, dest)
            with zipfile.ZipFile(dest) as z:
                self.assertNotIn(f"benefits/{second}.md", z.namelist())
                self.assertEqual(json.loads(z.read("changes.json")),
                                 {"added": [], "changed": [first], "removed": [second]})
            for bad in ["", wiki.encode(dict(row, raw_payload="private")),
                        wiki.encode(row)+"\n"+wiki.encode(row)]:
                src.write_text(bad)
                with self.assertRaises(ValueError):
                    wiki.build(src, dest)
            self.assertTrue(zipfile.is_zipfile(dest))


if __name__ == "__main__":
    unittest.main()
