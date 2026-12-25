import unittest

from update import missing, published


def file(name: str, yanked: bool | str = False) -> dict:
    return {"filename": name, "yanked": yanked}


class Update(unittest.TestCase):
    def test_only_releases_with_a_built_package_count(self) -> None:
        index = {
            "files": [
                file("guardlint-0.10.0-py3-none-win_amd64.whl"),
                file("guardlint-0.2.0-py3-none-win_amd64.whl"),
                file("guardlint-0.2.0-py3-none-macosx_11_0_arm64.whl"),
                file("guardlint-0.3.0.dev1-py3-none-win_amd64.whl"),
                file("guardlint-0.4.0.tar.gz"),
                file("guardlint-0.5.0-py3-none-win_amd64.whl", yanked="broken"),
            ]
        }
        self.assertEqual(published(index), ["0.2.0", "0.10.0"])

    def test_adds_newer_versions_and_a_current_one_without_a_tag(self) -> None:
        versions = ["0.1.0", "0.2.0", "0.3.0", "0.10.0"]
        self.assertEqual(missing(versions, "0.2.0", set()), ["0.2.0", "0.3.0", "0.10.0"])
        self.assertEqual(missing(versions, "0.2.0", {"v0.2.0"}), ["0.3.0", "0.10.0"])
        self.assertEqual(missing(versions, "0.10.0", {"v0.10.0"}), [])


if __name__ == "__main__":
    unittest.main()
