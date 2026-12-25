{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.rshell.authPrompt;
  system = pkgs.stdenv.hostPlatform.system;
  defaultPackage = self.packages.${system}.pinentry;
in
{
  options.programs.rshell.authPrompt = {
    enable = lib.mkEnableOption "rshell unified authentication prompt helpers";

    package = lib.mkOption {
      type = lib.types.package;
      default = defaultPackage;
      description = "Package providing the lightweight rshell-pinentry and rshell-ssh-askpass binaries.";
    };

    pinentry.enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Configure gpg-agent to use rshell-pinentry for GPG and SSH key signing.";
    };

    sshAskpass.enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Set SSH_ASKPASS and SSH_ASKPASS_REQUIRE to use rshell-ssh-askpass.";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    services.gpg-agent.pinentry.package = lib.mkIf cfg.pinentry.enable cfg.package;

    home.sessionVariables = lib.mkIf cfg.sshAskpass.enable {
      SSH_ASKPASS = "${cfg.package}/bin/rshell-ssh-askpass";
      SSH_ASKPASS_REQUIRE = "prefer";
    };
  };
}
