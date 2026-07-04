# Security Policy

Please report vulnerabilities privately through GitHub Security Advisories for
`nakedcity/lulu-coding-agent`. Do not open a public issue for suspected
vulnerabilities.

LULU - Local Coding Agent includes a built-in secret-redaction layer that scrubs
common credential patterns at model-request serialization boundaries and
selected tool-data paths. It reduces accidental exposure, but it is pattern
based and cannot guarantee that every sensitive value in arbitrary files,
prompts, command output, or web content will be removed.
