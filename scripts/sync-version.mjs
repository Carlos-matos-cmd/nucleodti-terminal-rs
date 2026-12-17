import fs from "node:fs";

const raw = (process.argv[2] || "").trim();
const version = raw.replace(/^[vV]/, "");

if (!version) {
  console.log("Nenhuma versao externa informada; mantendo versao do repositorio.");
  process.exit(0);
}

if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
  console.error(`Formato de versao invalido: "${raw}". Use semver como v0.1.0 ou 0.1.0.`);
  process.exit(1);
}

console.log(`Sincronizando versao do NucleoDTI Terminal para ${version}...`);

for (const jsonPath of ["package.json", "src-tauri/tauri.conf.json"]) {
  const parsed = JSON.parse(fs.readFileSync(jsonPath, "utf8"));
  parsed.version = version;
  fs.writeFileSync(jsonPath, `${JSON.stringify(parsed, null, 2)}\n`, "utf8");
}

if (fs.existsSync("package-lock.json")) {
  const lock = JSON.parse(fs.readFileSync("package-lock.json", "utf8"));
  lock.version = version;
  if (lock.packages && lock.packages[""]) {
    lock.packages[""].version = version;
  }
  fs.writeFileSync("package-lock.json", `${JSON.stringify(lock, null, 2)}\n`, "utf8");
}

const cargoTomlPath = "src-tauri/Cargo.toml";
const cargoToml = fs.readFileSync(cargoTomlPath, "utf8");
const updatedCargoToml = cargoToml.replace(/^version\s*=\s*"[^"]+"/m, `version = "${version}"`);
fs.writeFileSync(cargoTomlPath, updatedCargoToml, "utf8");

console.log(`Versao sincronizada com sucesso: ${version}`);
