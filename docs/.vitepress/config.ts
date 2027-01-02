import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { defineConfig } from "vitepress";

const repository = "https://github.com/eliasthecactus/mountli";
const site = "https://eliasthecactus.github.io/mountli/";
// Browsers keep the icon for a long time. A new one gets another address, so that nobody sees the old one.
const icon = readFileSync(new URL("../public/icon.png", import.meta.url));
const logo = `/icon.png?v=${createHash("sha256").update(icon).digest("hex").slice(0, 8)}`;
const description = "Your servers and cloud storage as ordinary folders, on computers, on phones and in a browser.";

export default defineConfig({
  title: "Mountli",
  description,
  base: "/mountli/",
  lang: "en",
  cleanUrls: true,
  lastUpdated: true,
  // A link that leads nowhere stops the build. That is the default, and it stays that way.
  ignoreDeadLinks: false,
  sitemap: { hostname: site },
  head: [
    ["link", { rel: "icon", href: `/mountli${logo}` }],
    ["meta", { name: "theme-color", content: "#0064d6" }],
    ["meta", { property: "og:title", content: "Mountli" }],
    ["meta", { property: "og:description", content: description }],
    ["meta", { property: "og:image", content: `${site}screens/computer-light.webp` }],
  ],
  themeConfig: {
    logo,
    search: { provider: "local" },
    socialLinks: [{ icon: "github", link: repository }],
    editLink: { pattern: `${repository}/edit/main/docs/:path`, text: "Suggest a change to this page" },
    outline: [2, 3],
    nav: [
      { text: "Guide", link: "/guide/what-is-mountli", activeMatch: "^/(guide|systems|storage)/" },
      { text: "Web client", link: "/web-client/", activeMatch: "^/web-client/" },
      { text: "Development", link: "/develop/start", activeMatch: "^/develop/" },
      { text: "Roadmap", link: "/project/roadmap", activeMatch: "^/project/" },
    ],
    sidebar: [
      {
        text: "Getting started",
        items: [
          { text: "What Mountli is", link: "/guide/what-is-mountli" },
          { text: "What it can do", link: "/guide/features" },
          { text: "Try it today", link: "/guide/try-it" },
          { text: "Install", link: "/guide/install" },
          { text: "The two dots", link: "/guide/two-dots" },
          { text: "From another program", link: "/guide/switch" },
          { text: "Changed in two places", link: "/guide/conflicts" },
          { text: "What others change", link: "/guide/changes" },
          { text: "Who has it open", link: "/guide/locks" },
          { text: "Earlier versions", link: "/guide/versions" },
          { text: "Trash", link: "/guide/trash" },
          { text: "More control", link: "/guide/control" },
          { text: "Command line", link: "/guide/command-line" },
          { text: "When something does not work", link: "/guide/troubleshooting" },
        ],
      },
      {
        text: "Your systems",
        items: [
          { text: "Compared", link: "/systems/" },
          { text: "Mac", link: "/systems/mac" },
          { text: "iPhone and iPad", link: "/systems/iphone" },
          { text: "Windows", link: "/systems/windows" },
          { text: "Linux", link: "/systems/linux" },
          { text: "Android", link: "/systems/android" },
        ],
      },
      {
        text: "Your storage",
        items: [
          { text: "Compared", link: "/storage/" },
          { text: "Nextcloud and WebDAV", link: "/storage/webdav" },
          { text: "SFTP", link: "/storage/sftp" },
          { text: "Network shares (SMB)", link: "/storage/smb" },
          { text: "FTP", link: "/storage/ftp" },
          { text: "S3", link: "/storage/s3" },
          { text: "More storage", link: "/storage/more" },
          { text: "Folder of this computer", link: "/storage/local" },
          { text: "Cloud accounts", link: "/storage/cloud-accounts" },
          { text: "Encrypted folders", link: "/storage/encrypted" },
          { text: "Moving from rclone", link: "/storage/rclone" },
        ],
      },
      {
        text: "Web client",
        items: [
          { text: "Files in a browser", link: "/web-client/" },
          { text: "Run it on a server", link: "/web-client/server" },
          { text: "Keep it safe", link: "/web-client/security" },
        ],
      },
      { text: "Security", items: [{ text: "How your data is protected", link: "/security" }] },
      {
        text: "Development",
        items: [
          { text: "Start here", link: "/develop/start" },
          { text: "Architecture", link: "/develop/architecture" },
          { text: "How a save works", link: "/develop/saving" },
          { text: "Write a provider", link: "/develop/providers" },
          { text: "Connect a system", link: "/develop/systems" },
          { text: "Calls of the engine", link: "/develop/calls" },
          { text: "Interface and look", link: "/develop/interface" },
          { text: "Tests", link: "/develop/testing" },
          { text: "Releasing", link: "/develop/releasing" },
        ],
      },
      {
        text: "Project",
        items: [
          { text: "Roadmap", link: "/project/roadmap" },
          { text: "Decisions", link: "/project/decisions" },
          { text: "Open source", link: "/project/open-source" },
          { text: "Changelog", link: "/project/changelog" },
        ],
      },
    ],
    footer: { message: "Released under the MIT licence.", copyright: "Made in public, by everybody who helps." },
  },
});
