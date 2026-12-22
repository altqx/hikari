# Registering HikariSub's OAuth apps

Only the owner runs this. It lets users sign in to GitHub, GitLab and Codeberg from HikariSub without making a token by hand. Until it is done, they can still sign in with a token.

```sh
python3 tools/human/oauth-apps/register.py
```

For each of the three sites it shows the page to open and what to fill in, then asks for the app's **public** ID and checks it with the site. You need an account on each site.

- **You can stop at any time** with Ctrl+C and run it again. Each ID is saved at once, and an ID that is already saved is kept unless you replace it.
- **Never paste a client secret.** HikariSub is a public client and has none. The script refuses anything that isn't shaped like the site's public ID, and saves nothing then. GitLab and Codeberg show a secret after saving; leave it there.
- `--check` checks the saved IDs again and changes nothing.

The IDs go into [`src/vcs/src/hosts/client_ids.json`](../../../src/vcs/src/hosts/client_ids.json). They are public and belong in the repository, so commit the file when you are done.

| Site | How users sign in with it |
| --- | --- |
| github.com | Device code. The browser sign-in needs a client secret on GitHub, so HikariSub doesn't offer it there |
| gitlab.com | Device code |
| codeberg.org | Browser, through `http://127.0.0.1` |
