export const title = "Glance guard: one tool call, from the hook to the answer";
export const state = (v: any) => {
  switch (v.phase) {
    case "arrived": return "A tool call arrives";
    case "objected": return "A detector asks";
    case "clear": return "No detector objects";
    case "judgingwrite": return "The judge reads the write";
    case "judging": return "The judge compares the call with your request";
    case "allowed": return "Allow: Claude Code's own permissions apply";
    case "asked": return "Ask you (a deny in dontAsk mode)";
    case "denied": return "Deny, with the rule and the reason";
    case "noanswer": return "No answer: Claude Code decides alone";
  }
  return v.phase;
};
export const step = (a: string, f: any, t: any) => {
  switch (a) {
    case "WavedThrough": return "the guard is paused or off, the tool is allowlisted, or the call reads a file";
    case "TooLarge": return "the call is too large to scan";
    case "GuardStops": return "the guard fails, or runs past its time limit";
    case "Detectors":
      if (t.objection === "deny") return "a detector denies";
      if (t.objection === "none") return "the detectors let it through";
      return "a detector asks, or the command is too long to parse";
    case "D5Denies": return "D5 denies the download or install";
    case "D5Asks": return "D5 asks about the download or install";
    case "HoldAsk": return "the ask stays";
    case "ToWriteJudge": return "D2 leaves the write to the judge [judge key]";
    case "WriteJudged": return t.judged === "allow" ? "the judge allows" : "the judge does not allow";
    case "Unjudged": return "nothing is at stake, or there is no judge key";
    case "ToJudge": return "the call matters [judge key]";
    case "Judged":
      if (t.judged === "allow") return "the judge allows";
      if (t.judged === "deny") return "the judge denies";
      return "the judge asks, or cannot answer";
    case "Done": return null;
  }
  return a;
};
