# Security

Please report a security problem privately: on GitHub, open the **Security** tab and choose **Report a vulnerability**. Please don't open a public issue for it.

The cache is meant for one developer's machine. It listens on a Unix socket, and for Gradle on a loopback address behind a secret. Reports about reading or changing another user's builds, or about a cached build that differs from a clean one, are especially useful.
