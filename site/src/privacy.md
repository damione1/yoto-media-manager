---
title: Privacy policy
description: "How Spool handles your data: local storage, account sign-in, GitHub update checks, the contact form, and no telemetry or automatic crash reporting."
layout: layouts/legal.njk
isLegal: true
loc:
  code: en
  dir: ""
  htmlLang: en
  ogLocale: en_US
permalink: /privacy/
---

# Privacy policy

Last updated: December 14, 2026

This policy covers the Spool desktop application for macOS and Windows and this website, developed by Damien Goehrig. Spool is an independent application, not affiliated with or endorsed by Yoto Ltd.

**Spool has no telemetry, usage analytics, advertising trackers or automatic crash reporting.** Your library stays on your computer. The developer does not operate a server that collects your library, your Yoto credentials or your activity in the app, and does not sell your data.

## Connecting your Yoto account

Sign-in uses OAuth with PKCE in your browser, on Yoto’s own sign-in page. Your password is entered on Yoto’s website; Spool never receives it. The app stores the access and refresh tokens needed to keep you connected locally, using your operating system’s secure credential storage.

With your authorization, the app accesses your Yoto library, playlists, icons, players and their settings, and sends changes or playback commands to Yoto. These permissions support the features you use. Your data is not sent to the developer.

When you add local audio or an image to a playlist in your Yoto account, the selected content and associated metadata are uploaded directly to Yoto’s services. Merely importing a local file or trimming it does not upload it. Yoto handles the information it receives under [its own privacy policy](https://us.yotoplay.com/legal/privacy-policy).

## Data on your computer

Your audio files, prepared versions, titles, images, editing settings and cached account data are stored locally. The app’s library is encrypted on disk. Originals outside the library and files you export to a playable format are outside that encrypted storage.

You can [export an encrypted backup of your library](/docs/backups/). You choose where it goes; the app does not send backups to the developer. Login sessions are excluded from these backups. If you save an export in a cloud-synced folder, that service handles the copy under its own terms.

## Application updates

The app contacts GitHub to check for and download application updates. These requests include ordinary connection information, such as your IP address and an app user agent containing its version. They do not include your Yoto tokens, audio library or usage history. See [GitHub’s privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

## Website and contact form

This website has no analytics or advertising trackers. When you use the [contact form](/contact/), your name, email address and message are sent by email to the developer so they can reply to you, and are not used for anything else. The form uses [Cloudflare Turnstile](https://www.cloudflare.com/privacypolicy/) to block spam; Cloudflare also hosts the website and processes ordinary connection information to serve it.

## Retention, disconnection and deletion

Local library data remains on your computer until you remove it. In **Account**, choose **Disconnect this account** to remove its stored login tokens and cached account data. Your personal audio and local work remain. Minimal references to confirmed uploads remain so the app can recognize content already published if you reconnect.

Disconnecting does not delete your Yoto account or content already uploaded to it. Manage that content through your Yoto account. For complete local removal, delete the app’s library/profile folder and any exports or backups you created after disconnecting. Uninstalling the app alone may leave these files behind.

Messages sent through the contact form are kept in the developer’s mailbox only as long as needed to handle your request. You can ask for their deletion at any time.

## Children’s privacy

Spool is intended for parents and other adults managing audio. It does not ask children to create an account or send children’s personal information to the developer. Any personal information in audio, titles or images you choose to upload is shared with Yoto as part of that content.

## Questions and changes

For questions about this policy or help accessing, exporting or deleting your data, use the [contact form](/contact/). Requests about data held by Yoto or another provider should be directed to that provider.

Changes to this policy will be published on this page with an updated date.
