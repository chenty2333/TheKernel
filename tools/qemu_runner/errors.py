"""Errors shared by the QEMU process, monitor, and screenshot oracle."""


class ProcessError(ValueError):
    """Raised when process interaction settings are inconsistent."""
