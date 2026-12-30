"""The Schwab helper's own output, masked (Trading Station).

Python imports this module at start (it sits in the image's site-packages).
Every line the helper writes to stdout or stderr (its log lines, the HTTP
server's, a traceback) passes through `mask` first: a run of 20 or more
key-like characters with a digit in it (a token, an account hash) and a run
of 6 or more digits (an account number) become [hidden]. httpx and httpcore,
which log each request's address (an account's hash is in it), log only
warnings. The same rule as the terminal's own scrub (crates/schwab words.rs).
"""

import io
import logging
import sys

MASKED = "[hidden]"
_KEYISH = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_.~+/=@%")


def _hide(run):
    digits = longest = 0
    for c in run:
        digits = digits + 1 if c.isdigit() else 0
        longest = max(longest, digits)
    if (len(run) >= 20 and any(c.isdigit() for c in run)) or longest >= 6:
        return MASKED
    return run


def mask(text):
    out, run = [], []
    for c in text:
        if c in _KEYISH:
            run.append(c)
        else:
            if run:
                out.append(_hide("".join(run)))
                run = []
            out.append(c)
    if run:
        out.append(_hide("".join(run)))
    return "".join(out)


class Masked(io.TextIOBase):
    """A text stream that masks each line before it is written."""

    def __init__(self, inner):
        self._inner = inner
        self._held = ""

    def write(self, s):
        self._held += s
        if "\n" in self._held:
            whole, _, self._held = self._held.rpartition("\n")
            self._inner.write(mask(whole) + "\n")
        if len(self._held) > 65536:
            self._inner.write(mask(self._held))
            self._held = ""
        return len(s)

    def flush(self):
        if self._held:
            self._inner.write(mask(self._held))
            self._held = ""
        self._inner.flush()

    def isatty(self):
        return False

    def fileno(self):
        return self._inner.fileno()

    @property
    def encoding(self):
        return self._inner.encoding

    def writable(self):
        return True


if not isinstance(sys.stdout, Masked) and sys.stdout is not None:
    sys.stdout = Masked(sys.stdout)
if not isinstance(sys.stderr, Masked) and sys.stderr is not None:
    sys.stderr = Masked(sys.stderr)
for _name in ("httpx", "httpcore"):
    logging.getLogger(_name).setLevel(logging.WARNING)
