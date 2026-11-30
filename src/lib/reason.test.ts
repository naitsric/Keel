import { describe, expect, it } from "vitest";
import i18next from "../i18n";
import { errorText, needsProjectSettings, needsSignIn, reasonText } from "./reason";

const t = (language: string) => i18next.getFixedT(language);

describe("a check whose tests were refused localhost", () => {
  const refused = { code: "checkFailed", exitCode: 1, localhostRefused: true };

  it("says so and names the setting that opens it, in both languages", () => {
    expect(reasonText(t("en"), refused)).toBe(`The check failed with code 1. Its tests tried to start or reach a server on localhost, which this project keeps closed. If they need to, turn on “${i18next.t("settings.localhost", { lng: "en" })}” in the project's settings.`);
    expect(reasonText(t("es"), refused)).toBe(`La verificación falló con código 1. Sus pruebas intentaron levantar o usar un servidor en localhost, que este proyecto tiene cerrado. Si lo necesitan, activa «${i18next.t("settings.localhost", { lng: "es" })}» en los ajustes del proyecto.`);
  });

  it("is fixed in the project's settings, and any other failed check isn't", () => {
    expect(needsProjectSettings(refused)).toBe(true);
    expect(needsProjectSettings({ code: "checkFailed", exitCode: 1 })).toBe(false);
    expect(needsProjectSettings({ code: "checkFailed", exitCode: 1, localhostRefused: false })).toBe(false);
    expect(reasonText(t("en"), { code: "checkFailed", exitCode: 1 })).toBe("The check failed with code 1.");
  });
});

describe("a stalled step with localhost closed", () => {
  const stalled = { code: "stalled", command: "pnpm next build", minutes: 10, cpuPercent: 0 };
  const closed = { ...stalled, localhostClosed: true };

  it("says the command may be waiting for a local port, and how to open it, in both languages", () => {
    expect(reasonText(t("en"), closed)).toBe(`No progress for 10 min. It's running “pnpm next build” at 0% CPU. This step has localhost closed, so the command may be waiting for a local port, though Keel can't tell. If it needs one, turn on “${i18next.t("settings.localhost", { lng: "en" })}” in the project's settings, then stop this step and try it again.`);
    expect(reasonText(t("es"), closed)).toBe(`Sin avances desde hace 10 min. Está corriendo «pnpm next build» con 0% de CPU. Este paso tiene localhost cerrado, así que puede que el comando esté esperando un puerto local, aunque Keel no puede saberlo. Si lo necesita, activa «${i18next.t("settings.localhost", { lng: "es" })}» en los ajustes del proyecto, detén este paso y vuelve a intentarlo.`);
  });

  it("says nothing of localhost when it isn't closed", () => {
    for (const language of ["en", "es"]) {
      expect(reasonText(t(language), stalled)).not.toContain("localhost");
      expect(reasonText(t(language), { ...stalled, localhostClosed: false })).not.toContain("localhost");
    }
  });
});

describe("a step waiting for localhost", () => {
  it("says what it needs, in both languages", () => {
    const waiting = { code: "localhostNeeded", why: "to build", seen: true };
    expect(reasonText(t("en"), waiting)).toBe("It needs localhost, which the project keeps closed.");
    expect(reasonText(t("es"), waiting)).toBe("Necesita localhost, que el proyecto tiene cerrado.");
  });

  it("says localhost was opened all the same when the step couldn't be started over", () => {
    const refused = { code: "blocked", reason: { code: "localhostOpenedNotStarted", detail: "boom" }, detail: null };
    expect(errorText(t("en"), refused)).toBe("The project now has localhost open, but the step couldn't be started over: boom. It still waits here: choose “Open” again to start it over, or close localhost in the project's settings.");
    expect(errorText(t("es"), refused)).toBe("El proyecto ya tiene localhost abierto, pero no se pudo volver a empezar el paso: boom. Sigue esperando aquí: elige «Abrir» otra vez para repetirlo, o cierra localhost en los ajustes del proyecto.");
  });
});

describe("a failed check Keel didn't send back to the builder by itself", () => {
  it("says how many times it failed and that Keel already sent it back, in both languages", () => {
    const atTheLimit = { code: "checkFailed", exitCode: 2, failedTimes: 3 };
    expect(reasonText(t("en"), atTheLimit)).toBe("The check failed 3 times, the last with code 2. Keel already sent the work back to the builder, and won't again on its own. It's your call now.");
    expect(reasonText(t("es"), atTheLimit)).toBe("La verificación falló 3 veces, la última con código 2. Keel ya le devolvió el trabajo al builder, y no lo hará otra vez por su cuenta. Ahora decides tú.");
  });

  it("doesn't say it failed 1 times when the approver had used the rounds", () => {
    const once = { code: "checkFailed", exitCode: 1, failedTimes: 1 };
    expect(reasonText(t("en"), once)).toBe("The check failed with code 1. This work had already gone back as often as Keel sends it on its own, so it's your call now.");
    expect(reasonText(t("es"), once)).toBe("La verificación falló con código 1. El trabajo ya se había devuelto las veces que Keel lo devuelve por su cuenta, así que ahora decides tú.");
  });

  it("says it failed again and the builder had changed nothing, so it didn't go back again", () => {
    const unchanged = { code: "checkFailed", exitCode: 1, unchanged: true };
    expect(reasonText(t("en"), unchanged)).toBe("The check failed again with code 1. The work had gone back, but the builder changed nothing, so Keel didn't send it back again. It's your call now.");
    expect(reasonText(t("es"), unchanged)).toBe("La verificación volvió a fallar con código 1. El trabajo se había devuelto, pero el builder no cambió nada, así que Keel no lo devolvió otra vez. Ahora decides tú.");
    expect(needsProjectSettings(unchanged)).toBe(false);
  });
});

describe("reasonText", () => {
  it("names the stuck command, in both languages", () => {
    const reason = { code: "stalled", command: "uv run pytest", minutes: 11, cpuPercent: 0.2 };
    expect(reasonText(t("es"), reason)).toBe("Sin avances desde hace 11 min. Está corriendo «uv run pytest» con 0% de CPU.");
    expect(reasonText(t("en"), reason)).toContain("uv run pytest");
  });

  it("says when no command is running", () => {
    expect(reasonText(t("en"), { code: "stalled", command: null, minutes: 4 })).toContain("no command is running");
  });

  it("gives the reset time of a usage limit when known", () => {
    expect(reasonText(t("en"), { code: "rateLimited", resetsAt: 1800000000 })).toContain("resets");
    expect(reasonText(t("en"), { code: "rateLimited", resetsAt: null })).not.toContain("resets");
  });

  it("says when Keel will continue a step by itself after a usage limit", () => {
    const resetsAt = Math.floor(Date.now() / 1000) + 3600;
    const continues = { code: "rateLimited", resetsAt, continuesAt: resetsAt + 60 };
    const english = reasonText(t("en"), continues);
    expect(english).toContain("Keel will continue this step by itself");
    expect(english).toContain(new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(new Date((resetsAt + 60) * 1000)));
    expect(reasonText(t("es"), continues)).toContain("Keel continuará este paso por su cuenta");
    // One it won't continue waits for the person, and says what it always said.
    expect(reasonText(t("en"), { code: "rateLimited", resetsAt })).not.toContain("by itself");
    expect(reasonText(t("en"), { code: "rateLimited", resetsAt })).toContain("resets");
    // Once that time is behind, it's no longer something to come.
    const past = { code: "rateLimited", resetsAt: 1700000000, continuesAt: 1700000060 };
    expect(reasonText(t("en"), past)).not.toContain("by itself");
    expect(reasonText(t("en"), past)).toContain("resets");
  });

  it("does not escape commands or paths", () => {
    const text = reasonText(t("en"), { code: "stalled", command: "echo 'a' && b", minutes: 1, cpuPercent: 0 });
    expect(text).toContain("echo 'a' && b");
  });
});

describe("a step skipped for the risks of what was asked", () => {
  it("names the risks it looks at in plain words, in both languages", () => {
    const reason = { code: "noMatchingRisks", risks: ["concurrency", "sharedContracts", "whatever"] };
    expect(reasonText(t("en"), reason)).toBe("What was asked names none of the risks it looks at (things happening at the same time, something other code depends on, something it couldn't name).");
    expect(reasonText(t("es"), reason)).toBe("Lo pedido no nombra ninguno de los riesgos que revisa (cosas que pasan al mismo tiempo, algo de lo que depende otro código, algo que no supo nombrar).");
  });

  it("says which step needs one that works out the change before it", () => {
    const reason = { code: "invalidWorkflow", problem: "risksNeedSpecifier", step: "state" };
    expect(reasonText(t("en"), reason)).toBe("“state” goes by the risks of what was asked, so a step that works out the change has to come before it.");
    expect(reasonText(t("es"), reason)).toBe("«state» se guía por los riesgos de lo pedido, así que antes tiene que haber un paso que defina el cambio.");
  });
});

describe("a step that fixes what was found, and the check that runs again", () => {
  it("says why it was left out, in both languages", () => {
    expect(reasonText(t("en"), { code: "nothingToFix" })).toBe("No review asked for changes and nothing was found unmet, so it didn't run.");
    expect(reasonText(t("es"), { code: "nothingToFix" })).toBe("Ninguna revisión pidió cambios y no se encontró nada sin cumplir, así que no corrió.");
    expect(reasonText(t("en"), { code: "nothingChangedSinceCheck" })).toBe("The same command already passed in this round and nothing has changed the code since, so it didn't run again.");
    expect(reasonText(t("es"), { code: "nothingChangedSinceCheck" })).toBe("El mismo comando ya pasó en esta ronda y nada cambió el código desde entonces, así que no volvió a correr.");
  });

  it("says what each one needs before it, in both languages", () => {
    const fix = { code: "invalidWorkflow", problem: "fixBeforeReview", step: "ship" };
    expect(reasonText(t("en"), fix)).toBe("“ship” fixes what was found, so a review or the step that checks what was asked has to come before it.");
    expect(reasonText(t("es"), fix)).toBe("«ship» corrige lo que se encontró, así que antes tiene que ir una revisión o el paso que comprueba lo pedido.");
    const repeat = { code: "invalidWorkflow", problem: "nothingToRepeat", step: "again" };
    expect(reasonText(t("en"), repeat)).toBe("“again” repeats a check, so one with the same command has to come before it.");
    expect(reasonText(t("es"), repeat)).toBe("«again» repite una verificación, así que antes tiene que haber una con el mismo comando.");
  });
});

describe("a step waiting for its project's turn", () => {
  it("names the step and the run that have the turn, and that it's about running commands", () => {
    const reason = { code: "waitingForProject", step: "builder", runId: "r44", title: "The runs' folders" };
    expect(reasonText(t("es"), reason)).toBe("Espera a que termine el paso «builder» de «The runs' folders». Cada corrida trabaja en su propia copia, pero un proyecto corre un solo paso con comandos a la vez.");
    expect(reasonText(t("en"), reason)).toBe("Waiting for the “builder” step of “The runs' folders” to finish. Each run works in its own copy, but a project runs one step with commands at a time.");
  });

  it("still says why when it doesn't know who has the turn", () => {
    expect(reasonText(t("es"), { code: "waitingForProject" })).toBe("Espera su turno. Cada corrida trabaja en su propia copia, pero un proyecto corre un solo paso con comandos a la vez.");
    expect(reasonText(t("en"), { code: "waitingForProject" })).toBe("Waiting for its turn. Each run works in its own copy, but a project runs one step with commands at a time.");
    // What Rust reads back from a reason saved before it said who has the turn.
    expect(reasonText(t("en"), { code: "waitingForProject", step: "", runId: "", title: "" })).toBe("Waiting for its turn. Each run works in its own copy, but a project runs one step with commands at a time.");
  });

  it("still names the step when it can't name the run", () => {
    const reason = { code: "waitingForProject", step: "builder", runId: "r44", title: "" };
    expect(reasonText(t("es"), reason)).toBe("Espera a que termine el paso «builder» de otra corrida. Cada corrida trabaja en su propia copia, pero un proyecto corre un solo paso con comandos a la vez.");
    expect(reasonText(t("en"), reason)).toBe("Waiting for the “builder” step of another run to finish. Each run works in its own copy, but a project runs one step with commands at a time.");
  });
});

describe("what's said about a verifier", () => {
  const JARGON = /\bspec\b|\[TBC\]|acceptance|\bscope\b|edge case|assumption|\bdelta\b|criteria/i;

  it("names the step that needs a specifier, in both languages", () => {
    const reason = { code: "invalidWorkflow", problem: "verifierNeedsSpecifier", step: "verify" };
    expect(reasonText(t("en"), reason)).toBe("“verify” goes through what has to be true, so a step that works out the change has to come before it.");
    expect(reasonText(t("es"), reason)).toBe("«verify» repasa lo que tiene que cumplirse, así que antes tiene que haber un paso que defina el cambio.");
  });

  it("is in plain words wherever a person reads it", () => {
    for (const language of ["en", "es"]) {
      const say = t(language);
      const texts = [
        say("run.verifyMet", { count: 3, total: 4 }),
        say("run.verifyUnmet", { count: 1 }),
        say("run.verifyUnverified", { count: 1 }),
        say("run.verifyNone", { count: 4 }),
        ...["met", "unmet", "unverified"].map((result) => say(`run.verifyResult.${result}`)),
        ...["noEvidence", "noCheckPassed", "leftOut", "noTest", "notRun"].map((why) => say(`run.verifyWhy.${why}`)),
        ...["byReviews", "notRun", "noTest", "noCheckPassed", "noEvidence", "leftOut", "seeEvidence"].flatMap((why) => [1, 2].map((count) => say(`run.notProvenWhy.${why}`, { count, where: say("run.whatProves") }))),
        say("activity.verifyAnswer"),
        say("activity.verificationCorrected", { count: 2 }),
        say("activity.verificationDropped", { count: 2 }),
        say("invalidWorkflow.verifierNeedsSpecifier", { step: "x" }),
        say("invalidWorkflow.whenBeforeBuild", { step: "x" }),
        say("invalidSettings.sensitivePaths", { value: "x" }),
        say("reasons.treatedAsSmall"),
        say("reasons.nothingSkippedToRun"),
        say("reasons.keptAsking", { rounds: 3 }),
        say("run.questionNoneRecommended"),
        say("run.questionsUseRecommendedNone"),
        say("run.questionsExtraRound"),
        say("run.questionsAnswerEach"),
        say("workflows.results.criteriaMet"),
        say("workflows.results.criteriaUnmet"),
        say("workflows.results.criteriaUnverified"),
        say("workflows.results.criteriaUnverifiedNote"),
        say("workflows.results.nothingChecked"),
        say("workflows.roleVerifier"),
      ];
      for (const text of texts) expect(text).not.toMatch(JARGON);
      // A key with no text would pass for plain words.
      for (const text of texts) expect(text).not.toMatch(/^[a-z]\w*(\.\w+)+$/i);
    }
  });
});

describe("what a specifier got wrong", () => {
  const JARGON = /\bspec\b|\[TBC\]|acceptance criteria|\bscope\b|edge case|assumption|\bdelta\b|criteria/i;

  it("says what's wrong in plain words, in both languages", () => {
    const reason = { code: "specNotUsable", problems: [{ code: "summaryTooLong", chars: 240, limit: 200 }, { code: "tooManyRecommended", id: "Q2", count: 2 }, { code: "leftUnresolved" }] };
    const english = reasonText(i18next.getFixedT("en"), reason);
    expect(english).toContain("has 240 characters, and the limit is 200");
    expect(english).toContain("question Q2 has 2 recommended options");
    expect(english).not.toMatch(JARGON);
    const spanish = reasonText(i18next.getFixedT("es"), reason);
    expect(spanish).toContain("tiene 240 caracteres y el límite es 200");
    expect(spanish).not.toMatch(JARGON);
  });

  it("says when Keel couldn't check the answer at all, and that it doesn't count", () => {
    const reason = { code: "specNotChecked", detail: "no such table: joint_change" };
    const english = reasonText(i18next.getFixedT("en"), reason);
    expect(english).toBe("Keel couldn't read what it needed to check this answer, so it doesn't count: no such table: joint_change. Try it again.");
    const spanish = reasonText(i18next.getFixedT("es"), reason);
    expect(spanish).toBe("Keel no pudo leer lo que necesitaba para revisar esta respuesta, así que no cuenta: no such table: joint_change. Inténtalo de nuevo.");
    for (const text of [english, spanish]) expect(text).not.toMatch(JARGON);
  });

  it("has a sentence for everything that can go wrong, with no jargon in it", () => {
    for (const language of ["en", "es"]) {
      const problems = i18next.getResource(language, "translation", "specProblems") as Record<string, string>;
      expect(Object.keys(problems)).toEqual(["criterionNeedsText", "questionNeedsText", "tooManyChanges", "tooManyLimits", "unreadable", "noSummary", "summaryTooLong", "noCriteria", "tooManyCriteria", "criterionTooLong", "criterionNeedsId", "repeatedCriterion", "tooManyDecided", "decidedTooLong", "tooManyQuestions", "questionTooLong", "questionNeedsId", "repeatedQuestion", "wrongNumberOfOptions", "optionTooLong", "repeatedOption", "tooManyRecommended", "leftUnresolved", "noParts", "tooManyParts", "unknownProject", "repeatedPart", "tooManyTogether", "tooManyContract", "contractNeedsText", "contractTooLong", "contractUnknownProject", "contractWithoutPart"]);
      for (const text of Object.values(problems)) expect(text).not.toMatch(JARGON);
    }
  });

  it("says when an answer doesn't belong to the questions", () => {
    const t = i18next.getFixedT("en");
    expect(errorText(t, { code: "blocked", reason: { code: "invalidAnswer", problem: "unanswered", question: "Q2" }, detail: null })).toBe("Question Q2 still needs an answer.");
    expect(reasonText(t, { code: "invalidAnswer", problem: "somethingNew", question: "Q2" })).toBe("That answer doesn't belong to these questions.");
  });
});

describe("a run whose copy Keel freed", () => {
  it("says when it went and that the record stays, in both languages", () => {
    const refused = { code: "blocked", reason: { code: "copyFreed" }, detail: null };
    expect(errorText(t("en"), refused)).toBe("Keel freed this run's private copy 7 days after it ended. The audit record of every step is still here.");
    expect(errorText(t("es"), refused)).toBe("Keel liberó la copia privada de esta corrida 7 días después de que terminó. El registro de auditoría de cada paso sigue aquí.");
  });
});

describe("errorText", () => {
  it("turns a backend error into a sentence", () => {
    expect(errorText(t("es"), { code: "blocked", reason: { code: "claudeLoggedOut" }, detail: null })).toContain("No has iniciado sesión");
    expect(errorText(t("en"), { code: "notARepo", reason: null, detail: "/tmp/x" })).toContain("/tmp/x");
    expect(errorText(t("en"), { code: "internal", reason: null, detail: "boom" })).toContain("boom");
  });
});

describe("needsSignIn", () => {
  it("is true only when signing in fixes it", () => {
    expect(needsSignIn({ code: "claudeLoggedOut" })).toBe(true);
    expect(needsSignIn({ code: "sessionRejected" })).toBe(true);
    expect(needsSignIn({ code: "rateLimited" })).toBe(false);
    expect(needsSignIn(null)).toBe(false);
  });
});

describe("settings errors", () => {
  it("names what's wrong with a setting", () => {
    expect(reasonText(t("es"), { code: "invalidSetting", field: "envReserved", value: "GH_TOKEN" })).toContain("GH_TOKEN");
    expect(reasonText(t("en"), { code: "invalidSetting", field: "serviceDuplicate", value: "db" })).toContain("two services");
    expect(reasonText(t("en"), { code: "serviceFailed", name: "db", detail: "nothing is listening on port 5432" })).toContain("nothing is listening");
  });
});
