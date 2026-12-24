"""The setup script of every Cinch library's PyPI project, the same file for each: the
metadata is pyproject.toml's, and this only marks the wheel as platform-specific.

The package is the fixed loader beside a prebuilt shared library, which setuptools sees as
pure Python: its wheel would say `Root-Is-Purelib: true`, so an installer puts it in purelib,
which some distributions keep apart from platlib, where a library for one platform belongs,
and auditwheel refuses a shared library there. So the distribution says it holds a binary,
which makes the wheel platlib, with the tags a ctypes library takes: any Python 3 (`py3`), no
Python ABI (`none`), and the platform pyproject.toml names (`linux_<arch>`), which auditwheel
narrows to a manylinux tag.
"""
from setuptools import Distribution, setup
from setuptools.command.bdist_wheel import bdist_wheel


class PlatformDistribution(Distribution):
    """Says the package holds a binary, so setuptools installs it into platlib."""
    def has_ext_modules(self):
        return True


class PlatformWheel(bdist_wheel):
    def get_tag(self):
        return 'py3', 'none', super().get_tag()[2]


setup(distclass=PlatformDistribution, cmdclass={'bdist_wheel': PlatformWheel})
