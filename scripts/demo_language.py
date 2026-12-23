"""What the browser itself says in the demos, such as the button of a file field: it is in the language of its environment,
and not of the page.
"""


def browser_env(language):
    """For Chromium, which reads these and not the `locale` of a Playwright context."""
    name = language.replace("-", "_")
    return {"LANGUAGE": name, "LC_ALL": f"{name}.UTF-8"}
