# steamcmd-rs

Mural's Steam access. Despite the name (kept for history), it no longer drives
SteamCMD: it drives [DepotDownloader](https://github.com/SteamRE/DepotDownloader).

- `DepotDownloader::sign_in` — QR code, or password then approval in the Steam
  app or a Steam Guard code. Progress arrives as `SignInEvent`s parsed from
  DepotDownloader's console output.
- Only a revocable session token is kept, under the state folder given to
  `DepotDownloader::new` (as `XDG_DATA_HOME`), never the password.
- `download_workshop_item`, `download_app` (with file filters), `saved_accounts`,
  `sign_out`.
