# Publishing the music catalog

This page is for the person who approves new music catalogs for all Soulbeet servers. You need no knowledge of the code. It takes about five minutes a month, on the GitHub website.

What the catalog is and what it costs a server is in [Music catalog](music-catalog.md). The first setup, with the signing keys, is in [Development](development.md#publishing).

## What happens each month

On the 6th of each month, early in the morning (UTC), GitHub builds a new catalog by itself. That takes about three hours. Then it stops and waits for you. **Nothing reaches a server before you approve it.**

| Month | What is built | Download for each server |
|---|---|---|
| January, April, July, October | A full catalog | about 4.9 GB |
| All others | A small file with only the albums that are newer than the full catalog | about 60 MB for each month since the full one |

## The mail

GitHub sends you a mail that says a deployment to **music-catalog** waits for your review. The link in it opens the run. Without the mail, open the repository on GitHub, choose **Actions**, then **Music catalog** on the left, then the newest run in the list. A run that waits for you is marked **Waiting**.

A mail that says the run **failed** means that nothing was published. See [When something goes wrong](#when-something-goes-wrong).

## What to look at

Scroll down on the page of the run to its summary. It starts with **Full catalog** or **New albums**, then one line with a date, the number of albums and two sizes.

For **New albums**, check that:

- the date is a few days ago
- the number of albums is about 80,000 for each month since the last full catalog. The first month after it has about 80,000, the second about 160,000
- the download is about 60 MB for each of these months
- the list below shows albums that really came out in the last two months, and you know some of the artists. The numbers at the end are dates: 20261218 is 18 December 2026

For a **Full catalog**, check that:

- the date is a few days ago
- it has a few more albums than the last full one, never fewer. There were about 4.7 million at the end of 2026
- the download is about 4.9 GB, a little more each time
- the scores of the sample searches are about the same as in the last full run. Open that run in the list to compare

If a number is half or double of what you expect, do not approve. Ask somebody who knows the code to look at the run.

## Where to click

1. On the page of the run, choose **Review deployments**.
2. Tick **music-catalog**.
3. Choose **Approve and deploy**. If something looks wrong, choose **Reject**. Servers then keep what they have.

A few minutes later the run gets a green check mark and you are done. Servers find the new catalog within a day. They download a small file within another day, and a full catalog within a week.

You have 30 days. After that GitHub ends the run and nothing is published.

## When a month was missed

Nothing breaks. Servers keep what they have, and only the newest albums are missing. The next small file has everything since the last full catalog, so nobody has to catch up.

If a full catalog was missed, the small files go on and grow a little each month. Start a full one by hand when you can.

After about 100 days without anything new, the settings of each server tell its administrator that newer music may be missing.

## Starting one by hand

1. Open **Actions**, then **Music catalog**, and choose **Run workflow**.
2. Leave the branch on `master`.
3. Choose **full** or **additions**. Additions are the small file. **by month** does what the calendar says.
4. Leave the field for the export empty. That takes the newest one.
5. Turn on **Publish to the catalog release after approval**. Without it, the run only builds.
6. Choose **Run workflow**. About three hours later it waits for your approval as usual.

## Taking a catalog back

Do this when a published catalog is wrong. Servers stop using it within about a day, also those with automatic updates off.

1. Find its name. It is in the summary of the run that built it and looks like `20270127-002619-1`. A full catalog and a small file have different names. Take back only the wrong one: without its small file, a full catalog goes on working. Without its full catalog, a small file is of no use.
2. Open `scripts/catalog/withdrawn` on GitHub, choose the pencil, add the name on a line of its own and save the change to `master`. Leave the older lines there.
3. Open **Actions**, then **Music catalog**, and choose **Run workflow**. Turn on **Build nothing, publish the list in scripts/catalog/withdrawn after approval**, and start it. Leave the field for the layout empty, unless you were told a number for it.
4. Approve it as above. This takes a minute, not hours.
5. When the reason is fixed, start a new build of the same kind by hand. If you took back a full catalog, the next monthly build is a full one, whatever the month.

## When something goes wrong

- **The build failed.** Open the run and choose **Re-run jobs**, then **Re-run failed jobs**. The server of MusicBrainz is sometimes busy. If it fails twice, somebody who knows the code has to look.
- **The run failed after you approved it.** Re-run the failed jobs and approve again. That is safe: servers never see a half published catalog. If the message says **Build again**, start a new one by hand instead.
- **It says that something newer is published.** An old run waited while a newer one was approved. There is nothing to do.
- **No run came on the 6th.** GitHub turns off timers in a public repository after 60 days without a commit, and sends a mail about it. Open **Actions**, then **Music catalog**, and choose **Enable workflow**. Then start one by hand.
