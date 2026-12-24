# Single sign-on (OpenID Connect)

This guide sets up sign-in through an OpenID Connect provider and explains how those sign-ins map to Soulbeet accounts.

## What it does

Soulbeet can sign users in through an OpenID Connect provider such as [Pocket ID](https://pocket-id.org), Authelia, Authentik or Keycloak. The login page then shows a **Sign in with ...** button next to the password form, which keeps working.

Read the [warning about names](#warning-the-same-name-joins-the-same-account) before you turn it on.

## Setup

1.  At your provider, create a client:
    -   The provider sends users back to `/api/auth/oidc/callback` at the address they started from, so register that path for each address people sign in from as a redirect URI, for example `https://soulbeet.example.com/api/auth/oidc/callback` and `http://192.168.1.10:9765/api/auth/oidc/callback`.
    -   Register each address exactly, never a wildcard or pattern: Soulbeet builds the address from the request, so a pattern would let a forged request send a sign-in to another site.
    -   When Soulbeet can be reached from the internet, set `PUBLIC_URL` or `OIDC_REDIRECT_URL`. With `PUBLIC_URL` or `OIDC_REDIRECT_URL` set, only that address is used: a sign-in started at another address moves there first, and single sign-on is linked in Settings there.
    -   Soulbeet always sends PKCE, so the client can be public (no secret) if the provider allows it.
    -   Restrict who may sign in at the provider (Pocket ID: allowed user groups on the client).
2.  Set the variables, for example:
    ```yaml
    environment:
      - OIDC_ISSUER_URL=https://id.example.com
      - OIDC_CLIENT_ID=<client id>
      - OIDC_CLIENT_SECRET=<client secret>
      - OIDC_PROVIDER_NAME=Pocket ID
    ```
3.  Restart. A configuration error leaves single sign-on off. It is logged at startup and shown in **Settings > System > Security Checks**.

## Native Browser SSO and QR Device Pairing

Once OpenID Connect is enabled for the Web UI, native Android and Desktop clients work immediately with **no additional redirect URIs** required at your identity provider (Authentik, Authelia, Pocket ID, Keycloak, etc.).

### Zero-reconfig Native Browser SSO (Android & Desktop)

Instead of asking your identity provider to redirect directly to a mobile custom scheme or localhost port, Soulbeet bounces native sign-ins through its existing web callback (`/api/auth/oidc/callback`) and hands a short-lived, single-use, PKCE-bound (`S256`) handoff code back to the native app:

1. The native client opens the system browser (Chrome Custom Tabs on Android; the default desktop browser on Linux/Windows) to Soulbeet's OIDC start endpoint with a `code_challenge`, `client_state`, and `native_redirect`.
2. Soulbeet strictly allowlists only two native return targets:
   - **Android:** exact `soulbeet://auth/callback`
   - **Desktop:** RFC 8252 IPv4 loopback `http://127.0.0.1:<port>/callback` (`port >= 1024`)
3. Your identity provider authenticates the user and returns to your already-registered `/api/auth/oidc/callback` URL.
4. Soulbeet verifies the OIDC flow, mints a single-use handoff code, and redirects the browser to the native callback (`soulbeet://auth/callback` or `http://127.0.0.1:<port>/callback`).
5. The native app verifies `state` and redeems the code alongside its PKCE `code_verifier` via `POST /api/auth/handoff/exchange` to receive a scoped session token.

Because the identity provider only ever sees `/api/auth/oidc/callback`, adding Android or Desktop clients requires zero provider reconfiguration.

### QR Device Pairing (`Link a Device`)

Any signed-in user (whether authenticated via OIDC, password, or reverse-proxy header auth) can link a phone, computer or TV without re-entering their password.

1. Open **Settings > Account > Link a Device** in the web, desktop or Android app to generate a short-lived QR code and human-readable pairing code (`POST /api/auth/pairing/create`).
2. On **Android**, scan the QR code during Onboarding using the built-in FOSS CameraX + ZXing scanner (or type the pairing code). On **Desktop**, choose **Pairing Code**, then paste the full pairing link or enter the server address and eight-character code.
3. The native client redeems the code via `POST /api/auth/pairing/redeem`, while the app that made the code polls `GET /api/auth/pairing/status` and shows which device signed in (unused codes can be cancelled at any time via `POST /api/auth/pairing/revoke`, and closing the dialog does so).

A code works once and for 90 seconds. The status answers `expires_in_secs` for a code that still waits, so an app can hide it in time without relying on its own clock. Too many codes in a short time answer `429` with `{"reason":"wait","seconds":42}` in the error details.

After five incorrect manual entries, the server retires the short codes on pending pairings. Their QR codes still work until they expire or you cancel them. If you need to type a new code, reopen **Link a Device** after the retry delay. Manual entry limits do not interrupt native single sign-on.

## Settings

| Variable | Description | Default |
|----------|-------------|---------|
| `OIDC_ISSUER_URL` | Issuer of your OpenID Connect provider. Setting it turns on single sign-on | |
| `OIDC_CLIENT_ID` | Client ID registered at the provider | |
| `OIDC_CLIENT_SECRET` | Client secret. Leave unset for a public client (PKCE only) | |
| `OIDC_REDIRECT_URL` | Optional. One callback for every sign-in, `https://<your soulbeet>/api/auth/oidc/callback`. Without it, the provider sends users back to the address they started at (`PUBLIC_URL` when set) | |
| `OIDC_PROVIDER_NAME` | Name on the login button ("Sign in with ...") | `SSO` |
| `OIDC_SCOPES` | Scopes to request (`openid` is always added) | `openid profile email` |
| `OIDC_USERNAME_CLAIM` | ID token claim used as the Soulbeet username | `preferred_username` |
| `OIDC_AUTO_REGISTER` | Create an account on first sign-in when none has that username | `true` with `REGISTRATION=open`, else `false` |
| `OIDC_LINK_BY_USERNAME` | On a first sign-in, link the existing plain user account of that username. Admin accounts are never linked this way. Set `false` to refuse such a sign-in instead. Read the [warning](#warning-the-same-name-joins-the-same-account) | `true` |

`PUBLIC_URL`, `REGISTRATION` and the other variables are in [configuration.md](configuration.md).

## How accounts are matched

-   An account is tied to the provider's user (its issuer and `sub`), so renaming the user at the provider does not change accounts.
-   **The same name joins the same account**: when a plain user account already has the name `OIDC_USERNAME_CLAIM` gives (ignoring letter case, like every sign-in) and no single sign-on link yet, a first sign-in joins that account and links it, which signs the account out of its other sessions. An account linked to another identity is never joined. Read the [warning](#warning-the-same-name-joins-the-same-account) on when to turn this off.
-   **Admin accounts are never joined by name.** Soulbeet refuses a first sign-in matching an existing admin account, even with `OIDC_LINK_BY_USERNAME=true`. The admin signs in with their password and links single sign-on in **Settings > Account**.
-   **No account of that name**: a first sign-in creates one as a plain user when `OIDC_AUTO_REGISTER` is on. `OIDC_AUTO_REGISTER` is on by default only with `REGISTRATION=open`.
    -   With Navidrome, an account that single sign-on creates takes that name: if the Navidrome user of that name is someone else, they cannot sign in until an admin deletes that account.
    -   With `OIDC_AUTO_REGISTER` off, new listeners need an account first. With `REGISTRATION=navidrome`, they sign in once with their Navidrome password. With `REGISTRATION=admin`, an admin creates the account in **Settings > Users & Libraries**. The next single sign-on links the account unless `OIDC_LINK_BY_USERNAME=false`. In that case, sign in with the password and link it in **Settings > Account**.
-   **Email as the username**: with `OIDC_USERNAME_CLAIM=email`, a sign-in is accepted only when the provider says the address is verified (`email_verified` is `true`). A missing or any other value is refused.

## Warning: the same name joins the same account

**By default, whoever holds a name at the provider gets the plain user account of that name in Soulbeet.** Admin accounts are the exception: they are never joined by name, so someone at the provider who picks the name `admin` does not become a Soulbeet admin. Unlinking a user account taken this way, or an admin setting its password (which removes the link), only helps once `OIDC_LINK_BY_USERNAME` is `false` or the name at the provider is changed: the next sign-in under that name links it again.

### When the default is fine

The default is fine for a family, friends or local instance where the admin runs the provider too, creates the accounts there, and people cannot pick or change their own username at the provider. Some providers let users edit their own username unless the admin turns that off (Pocket ID does by default), so check that setting before you keep the default.

With `REGISTRATION=navidrome`, the admin also creates the Navidrome accounts: give them the same names as at the provider. Then the same name means the same person, and existing Soulbeet users just click **Sign in with ...**.

### When to turn it off

Set `OIDC_LINK_BY_USERNAME=false` if any of these is true:

-   People can sign up at the provider by themselves, or change their username there (or the claim `OIDC_USERNAME_CLAIM` names).
-   The provider is shared with people who should not all get into Soulbeet, such as a company or public provider.
-   Soulbeet runs with `REGISTRATION=open`, or strangers can create accounts in it some other way. Someone can register a name with a password first; the real person's first single sign-on then joins that account, and the stranger keeps the password.
-   Soulbeet runs with `REGISTRATION=navidrome`, and a Navidrome user may have the same name as a different person at the provider. A Navidrome user who signed in to Soulbeet once has an account, and the first single sign-on under that name joins it, with that user's Navidrome library, ratings and playlists.

With it off, a first sign-in under the name of an existing account is refused. The owner signs in with their password and links single sign-on in **Settings > Account**.

With `OIDC_AUTO_REGISTER` off, a refused first sign-in reads the same whether the name is free or taken, on the page, in its address and in the apps, so nobody can find out here which accounts exist. With it on, a free name gets an account, so this refusal does tell that the name is taken. The server log has the reason either way.

## Linking and unlinking

-   **Linking** in **Settings > Account** also works when your name at the provider differs from your Soulbeet username.
    -   They enter their current password first, the one the login form takes (their Navidrome password for an account that has only that), so a session left open is not enough to link someone else's identity to the account.
    -   Linking sends them to the provider and back. Soulbeet asks the provider to make them sign in there again, and Settings then shows the name of the identity linked, so they can check that it is theirs and not a provider session someone else left open in that browser.
    -   An identity is linked to one account only, and an account to one identity.
-   **Changing their own password** asks for the current one the same way, so such a session cannot set a new one first. A user who changes their own password keeps their link.
-   You can **unlink** single sign-on in **Settings > Account** if the account retains a Soulbeet password or a stored Navidrome password.
-   **Admins** see in **Settings > Users & Libraries** which accounts use single sign-on, with the name of the identity at the provider, and which have no password, and can unlink any of them with **Manage** next to the person. An admin who sets the password of another account also removes its link, so whoever held that identity is out (see the [warning](#warning-the-same-name-joins-the-same-account) for a link made by name).
-   **An account with no password at all** gets one from an admin, which also removes its single sign-on link, so the user's next single sign-on joins it again by name (a plain user account only), or they link it in Settings.
-   Linking, unlinking or a new password signs the account out everywhere else.

## Navidrome

An account created through single sign-on has no password and no Navidrome password yet, and a banner says so. A Navidrome login with the same username does not join it, because the provider and Navidrome may give that name to different people. Instead, the user enters their Navidrome password under **Connect Navidrome** in **Settings > Account**. Soulbeet checks it with Navidrome for the account's own username and stores it. Any account can do this, also to store a Navidrome password that changed.

Alternatively, if you run Navidrome with **Externalized Authentication** (`ND_REVERSEPROXYWHITELIST` and `ND_REVERSEPROXYUSERHEADER`), see the section below to let Soulbeet authenticate to Navidrome with a trusted user header instead of storing plaintext Navidrome passwords.

## Reverse-proxy header authentication and Navidrome Externalized Auth

Deployments behind forward-auth reverse proxies (such as Authelia, Authentik, Traefik, Caddy, or Nginx) often disable passwords in Navidrome and authenticate users with a header such as `Remote-User` or `X-Authentik-Username`. Soulbeet supports both directions of this setup as **opt-in** settings (both are disabled by default).

### 1. Outbound header to Navidrome (`NAVIDROME_PROXY_USER_HEADER`)

When Navidrome is configured with `ND_REVERSEPROXYWHITELIST` (matching Soulbeet's container or host subnet, for example `172.18.0.0/16` or `127.0.0.1/32`) and `ND_REVERSEPROXYUSERHEADER` (default `Remote-User`), set `NAVIDROME_PROXY_USER_HEADER` in Soulbeet to the exact same header name:

```yaml
services:
  navidrome:
    environment:
      - ND_REVERSEPROXYWHITELIST=172.18.0.0/16
      - ND_REVERSEPROXYUSERHEADER=Remote-User
  soulbeet:
    environment:
      - NAVIDROME_URL=http://navidrome:4533
      - NAVIDROME_PROXY_USER_HEADER=Remote-User
```

For any user without a stored Navidrome password (for example, users who signed in via OIDC or reverse-proxy header auth), Soulbeet sends `<NAVIDROME_PROXY_USER_HEADER>: <username>` on Navidrome Subsonic and native API requests and captures Navidrome's `X-ND-Authorization` JWT automatically. Users who do have a stored Navidrome password continue using standard password authentication.

When Navidrome authenticates a listener by header, Soulbeet routes that listener’s browser, desktop player and phone through `/api/navidrome-proxy`. This remains true when `NAVIDROME_PUBLIC_URL` is set for other accounts. A listener who signed in through a browser and has a stored Navidrome password can still use the direct address.

### 2. Inbound trusted proxy authentication (`TRUST_PROXY_AUTH_HEADER` + `TRUST_PROXY_AUTH_CIDRS`)

To let a forward-auth reverse proxy sign users into Soulbeet via `POST /api/auth/proxy-login`:

```yaml
services:
  soulbeet:
    environment:
      - TRUST_PROXY_AUTH_HEADER=Remote-User
      - TRUST_PROXY_AUTH_CIDRS=127.0.0.1/32,172.18.0.0/16
```

| Variable | Description | Default |
|----------|-------------|---------|
| `TRUST_PROXY_AUTH_HEADER` | Inbound HTTP header carrying the proxy-authenticated username (for example `Remote-User` or `X-Authentik-Username`). Never honored unless `TRUST_PROXY_AUTH_CIDRS` is also set and valid | disabled |
| `TRUST_PROXY_AUTH_CIDRS` | Comma-separated IPv4/IPv6 CIDR allowlist of reverse-proxy peer IPs permitted to send `TRUST_PROXY_AUTH_HEADER` (for example `127.0.0.1/32,172.18.0.0/16,::1/128`). Invalid CIDRs fail closed and disable proxy header auth | disabled |
| `NAVIDROME_PROXY_USER_HEADER` | Outbound HTTP header name sent by Soulbeet to Navidrome when Navidrome runs with `ReverseProxyWhitelist` + `ReverseProxyUserHeader` | disabled |

How inbound proxy authentication behaves:

-   **Strict fail-closed CIDR gate**: Soulbeet checks the actual TCP peer socket IP against `TRUST_PROXY_AUTH_CIDRS`. It never trusts `X-Forwarded-For` or `Forwarded` for this check, rejects requests with duplicate header values, and rejects all requests if `TRUST_PROXY_AUTH_CIDRS` is unset, empty, or contains any invalid CIDR.
-   **Registration policy**: existing Soulbeet accounts matching the header username sign in immediately. For unknown usernames, `REGISTRATION=admin` refuses the login, `REGISTRATION=open` creates a passwordless standard user account, and `REGISTRATION=navidrome` creates a passwordless standard user account only when Navidrome verifies the user via `NAVIDROME_PROXY_USER_HEADER`. Newly provisioned accounts never receive the admin role automatically.

### Security warnings (read before enabling)

> [!CAUTION]
> **Never expose Navidrome or Soulbeet directly to untrusted networks when reverse-proxy header authentication is enabled.**
>
> -   **Isolate Navidrome's port**: any host inside `ND_REVERSEPROXYWHITELIST` can impersonate any Navidrome user (including admins) by sending `Remote-User`. Bind Navidrome to a private container network or loopback interface so only Soulbeet and your reverse proxy can reach it.
> -   **Keep `TRUST_PROXY_AUTH_CIDRS` as narrow as possible**: allowlist only the specific reverse proxy IP or internal proxy subnet (such as `127.0.0.1/32` or the dedicated proxy Docker bridge), never `0.0.0.0/0`.
> -   **Strip client-supplied headers at the proxy**: configure your reverse proxy to unconditionally overwrite or drop any incoming `Remote-User` (or custom header) sent by browsers before setting the authenticated username.
> -   **Account mapping**: anyone your trusted proxy names in `TRUST_PROXY_AUTH_HEADER` signs in as the matching Soulbeet account, including an admin account if the proxy sends the admin's username. Make sure users cannot choose arbitrary usernames at your identity provider.

## Notes

-   **The provider button is missing**: when the login page could not ask Soulbeet for the ways to sign in, it shows **Retry options** in the button's place. The password form works meanwhile.
-   **Signing out** of Soulbeet does not sign you out of the provider. On a shared computer, sign out at the provider too, or the next person to click **Sign in with ...** gets your account.
-   **MCP clients**: signing in from an MCP client's authorization page goes back to it afterwards, as a password sign-in does, also after a failed single sign-on: the error page keeps the request. See [mcp.md](mcp.md).
-   **Changing providers** requires unlinking accounts in **Settings > Users & Libraries**. Set passwords for accounts that lack one, then have listeners sign in with the new provider. Ordinary accounts can link by name or through **Settings > Account**. Admins must link in **Settings > Account**.
