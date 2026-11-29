# Needs Vin

Owner-only steps. Each one is written so you can follow it without thinking. Do them in any order; none blocks the others. Tell me "done" (or paste what it asks for) when finished.

## 1. Trust the test certificate (2 minutes, once)
Why: lets the MSIX install on this laptop so I can test install/uninstall (A-MSIX-02..04). It only trusts packages signed by our own dev key.
1. Press the **Windows key**, type `powershell`.
2. On the right, click **Run as administrator**. Click **Yes** on the blue prompt.
3. Click into the blue window, paste this line (right-click pastes), press **Enter**:
   `Import-Certificate -FilePath "$env:LOCALAPPDATA\Editelier-dev\editelier-dev.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPeople`
4. You should see a line with `Thumbprint` and `CN=...`. That's it. Close the window.
5. Tell me "cert done".

## 2. Choose the LICENSE wording (10 seconds)
Reply with **A** or **B**:
- **A:** `Copyright (c) 2026 Vin's Atelier` (current, your earlier choice).
- **B:** `Copyright (c) 2026 Vincent Wesley (Vin's Atelier)` (the house rule for other projects).
My suggestion: **B** is a little stronger legally (a named person holds the copyright); **A** keeps your legal name off the app. Either is fine.

## 3. Trademark checks for "Editelier" (10 minutes)
Why: before reserving the name in the Microsoft Store. These three sites block automated searches, so they need a person.
**a. Singapore (IPOS)**
1. Open https://digitalhub.ipos.gov.sg
2. Click **Search** (top menu) → **Trade Marks** (no login needed; if it asks, choose "Search as guest").
3. In **Trade Mark Text**, type `editelier`. Leave everything else. Click **Search**.
4. Take a screenshot of the results (Windows key + Shift + S), or note "0 results".
5. Repeat with `editeli` (finds near matches).
**b. WIPO Global Brand Database**
1. Open https://branddb.wipo.int
2. In the big search box type `editelier`, press **Enter**.
3. On the left, under **Nice class**, tick **9** and **42** if they appear (skip if there are no results).
4. Screenshot or note the count.
**c. EU TMview**
1. Open https://www.tmdn.org/tmview
2. Type `editelier` in the search box, press **Enter**.
3. Screenshot or note the count.
**Report back:** "clear" if all three show nothing called Editelier (or nothing similar for software), otherwise send me the screenshots.

## 4. Microsoft Partner Center developer account (20 minutes, free)
Why: needed to publish on the Microsoft Store. Individual accounts are free.
1. Open https://storedeveloper.microsoft.com/
2. Click **Get started** / **Sign up**. Sign in with your personal Microsoft account (create one if needed).
3. Choose **Individual** developer. Country: **Singapore**.
4. Publisher display name: type `Vin's Atelier`.
5. Follow the identity check: photo of your ID + a selfie on your phone (it shows a QR code to scan).
6. Wait for the "verified" email (minutes to a few days).

## 5. Reserve the name "Editelier" (5 minutes, after step 4 is verified)
1. Open https://partner.microsoft.com/dashboard/apps-and-games/overview
2. Click **+ New product** → **MSIX or PWA app**.
3. Name: `Editelier` → **Check availability** → **Reserve product name**.
4. On the new app page, left menu: **Product management** → **Product identity**.
5. Copy these three lines and send them to me: **Package/Identity/Name**, **Package/Identity/Publisher**, **Package/Properties/PublisherDisplayName**.

## Optional
6. **Real footage for tuning the looks:** record 3–5 short phone clips **with no people in them** (a street, a room with a lamp, a sunset/sky, something colourful). Copy them to `C:\Coding Projects\editelier\test-media\owner\` (create the `owner` folder). They stay on your laptop and are never uploaded.
7. **HEVC Video Extensions** (US$0.99, only if you want to test iPhone/Android HEVC clips): Microsoft Store app → search `HEVC Video Extensions` (by Microsoft Corporation) → Get. Your call (costs money).
8. **Domain** (costs money, your call): editelier.app / editelier.dev were free on 2026-11-25. Without one, the landing page lives on a free `*.pages.dev` address.
9. **Commission a real Editelier logo** (optional): the current mark in `brand/` is in-house (D22).

## Done
- ~~Repo public~~ (2026-11-25). ~~Cloudflare login~~ (wrangler already logged in on this laptop).
