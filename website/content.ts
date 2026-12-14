import { technical } from "./technical";
import { home } from "./home";
import { app } from "./docs/app";
import { cli } from "./docs/cli";
import { config } from "./docs/config";
import { data } from "./docs/data";
import { harnesses } from "./docs/harnesses";
import { install } from "./docs/install";
import { overview } from "./docs/index";
import { mcp } from "./docs/mcp";
import { memory } from "./docs/memory";
import { mesh } from "./docs/mesh";
import { security } from "./docs/security";
import { servers } from "./docs/servers";
import { skills } from "./docs/skills";
import { sources } from "./docs/sources";
import { troubleshoot } from "./docs/troubleshoot";
import { vault } from "./docs/vault";
import { connect } from "./tutorials/connect";
import { containerstutorial } from "./tutorials/containers";
import { continuity } from "./tutorials/continuity";
import { curate } from "./tutorials/curate";
import { tutorials } from "./tutorials/index";
import { launch } from "./tutorials/launch";
import { learn } from "./tutorials/learn";
import { lifecycle } from "./tutorials/lifecycle";
import { meshtutorial } from "./tutorials/mesh";
import { overseer } from "./tutorials/overseer";
import { recovery } from "./tutorials/recovery";
import { secrets } from "./tutorials/secrets";
import { skills as skillstutorial } from "./tutorials/skills";
import type { Page } from "./types";

export const pages: Page[] = [
  home,
  overview,
  install,
  harnesses,
  app,
  memory,
  mcp,
  mesh,
  skills,
  servers,
  sources,
  vault,
  data,
  config,
  security,
  cli,
  troubleshoot,
  ...technical,
  tutorials,
  connect,
  continuity,
  containerstutorial,
  curate,
  secrets,
  skillstutorial,
  learn,
  launch,
  meshtutorial,
  overseer,
  recovery,
  lifecycle,
];
