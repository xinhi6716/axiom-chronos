"""Evidence and regression gate."""


def validate(*args, **kwargs):
    return ["not_implemented"]


def compare(*args, **kwargs):
    return {"verdict": "not_implemented", "passed": False}


def run_gate(*args, **kwargs):
    return {"verdict": "not_implemented", "passed": False}


def performance_unit(*args, **kwargs):
    return {"verdict": "not_implemented", "passed": False}


if __name__ == "__main__":
    print('{"verdict":"not_implemented","passed":false}')
