"""RED seam: APIs deliberately unavailable until implementation."""


def __getattr__(name):
    raise ImportError("not_implemented: " + name)


if __name__ == "__main__":
    print("not_implemented")
    raise SystemExit(1)
