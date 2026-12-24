/// Device-local UI limits. These supplement engine policy; they are not remote
/// authentication. Keys describe control families/targets, never driver names.
enum AccessFamily {
  inputRouting(
    'Input routing',
    'Which input feeds each channel',
  ),
  outputRouting(
    'Output patching',
    'What each output and USB send carries',
  ),
  micPreamps('Mic preamps', 'Input gain and 48V'),
  inputDsp(
    'Input processing',
    'EQ, filters, gate and compressor of inputs, and their presets',
  ),
  masterDsp('Output processing', 'EQ and dynamics of outputs, and their presets'),
  channelMute(
    'Channel mute',
    'Mutes of channels and returns. Mutes of sends and main stay open.',
  ),
  channelSolo('Channel solo', 'Strip solo, clear solo and key listen'),
  pan('Pan', 'Strip pan and send pan'),
  channelId('Names and icons', 'Channel names, colors and icons'),
  fx(
    'Effects',
    'Effects and the sends to them. Returns stay open.',
  );

  const AccessFamily(this.label, this.coverage);
  final String label;
  final String coverage;
  String get key => 'family:$name';
}

class AccessLimitOption {
  const AccessLimitOption(
    this.key,
    this.label,
    this.coverage, {
    this.available = true,
  });
  final String key;
  final String label;
  final String coverage;
  final bool available;
}

abstract interface class AccessLimitsStore {
  Set<String> get blockedAccess;
  String? get serverAccessSummary;
  List<AccessLimitOption> get accessOptions;
  bool get accessLocked;
  bool get accessHasPasscode;
  int get controlAccessEpoch;

  /// Changes with the limits and their passcode only, not with the mixer.
  int get accessRevision;
  Future<void> setAllAccessBlocked(bool blocked);
  Future<void> setAccessPasscode(String passcode, String confirmation);
  Future<void> lockAccess();
  Future<void> unlockAccess(String passcode);
  Future<void> changeAccessPasscode(
    String current,
    String next,
    String confirmation,
  );
  Future<void> removeAccessPasscode(String current);
  Future<void> setAccessBlocked(String key, bool blocked);
}
