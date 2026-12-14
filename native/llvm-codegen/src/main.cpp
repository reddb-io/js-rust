#include "diagnostics.h"
#include "emit.h"
#include "target.h"

#include "llvm/ADT/StringRef.h"
#include "llvm/Support/FormatVariadic.h"
#include "llvm/Support/JSON.h"
#include "llvm/Support/ErrorHandling.h"
#include "llvm/Support/TargetSelect.h"
#include "llvm/Support/raw_ostream.h"
#include "llvm/Target/TargetMachine.h"
#include "llvm/TargetParser/Host.h"

#include <optional>
#include <cstdlib>
#include <string>

using namespace llvm;

#ifndef JS_RUST_PACKAGE_VERSION
#define JS_RUST_PACKAGE_VERSION "0.0.0-dev"
#endif

namespace {

int version(int Argc, char **Argv) {
  if (Argc != 3 || StringRef(Argv[2]) != "--format=json")
    return js_rust::reportError("usage", "version requires --format=json");
  std::string Error;
  std::unique_ptr<TargetMachine> Machine = js_rust::createTargetMachine(
      js_rust::DefaultTarget, "2", Error);
  if (!Machine)
    return js_rust::reportError("target_machine_failed", Error);

  json::Array Targets;
  StringRef Backends = js_rust::TargetBackends;
  while (!Backends.empty()) {
    auto Split = Backends.split(',');
    Targets.push_back(Split.first);
    Backends = Split.second;
  }
  json::Array SupportedTargets;
  StringRef TargetsText = js_rust::AllowedTargets;
  while (!TargetsText.empty()) {
    auto Split = TargetsText.split(',');
    SupportedTargets.push_back(Split.first);
    TargetsText = Split.second;
  }
  json::Object Response{
      {"ok", true},
      {"protocol_version", js_rust::ProtocolVersion},
      {"js_rust_package_version", JS_RUST_PACKAGE_VERSION},
      {"llvm_version", LLVM_VERSION_STRING},
      {"host_triple", sys::getDefaultTargetTriple()},
      {"targets", std::move(Targets)},
      {"supported_targets", std::move(SupportedTargets)},
      {"default_target", js_rust::DefaultTarget},
      {"data_layout", Machine->createDataLayout().getStringRepresentation()},
  };
  outs() << formatv("{0}\n", json::Value(std::move(Response)));
  return 0;
}

} // namespace

int main(int Argc, char **Argv) {
  js_rust::installFatalDiagnosticHandler();
  // Process-isolated test seam for the fatal handler itself. It is inert in
  // every ordinary invocation and ensures a future LLVM fatal never becomes
  // an unstructured abort/stack trace in the Node caller.
  if (std::getenv("JS_RUST_LLVM_TEST_FATAL") != nullptr)
    report_fatal_error("js-rust LLVM fatal diagnostic self-test");
  if (Argc >= 2 && StringRef(Argv[1]) == "version")
    return version(Argc, Argv);
  if (Argc >= 2 && StringRef(Argv[1]) == "emit") {
    std::optional<js_rust::EmitOptions> Options =
        js_rust::parseEmitOptions(Argc, Argv);
    if (!Options)
      return js_rust::reportError(
          "usage",
          "emit requires --input <file> --output <file> and accepts "
          "--filetype <obj|asm> --target <triple> --opt-level <0|1|2|3|s|z> "
          "--relocation-model pic --diagnostic-format json "
          "--source-path <path>");
    return js_rust::emit(*Options);
  }
  return js_rust::reportError("usage",
                              "expected 'version --format=json' or 'emit'");
}
