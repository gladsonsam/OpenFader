/// A private projection of the engine actor's current access. The host
/// assigns this role. It is never persisted or sent back as a command.
class ClientPolicy {
  const ClientPolicy._(
    this.role,
    this.allowedStrips,
    this.allowMain,
    this.allowMainFaders,
    this.allowRename,
    this.allowRecall,
    this.allowFiles,
    this.maxFader,
    this.ownMixes,
    this.destinations,
    this.ownDestinations,
  );

  static const pending = ClientPolicy._(
    '',
    <int>{},
    false,
    false,
    false,
    false,
    false,
    0,
    <int>{},
    <String>{},
    <String>{},
  );

  final String role;
  final Set<int>? allowedStrips;
  final bool allowMain, allowMainFaders, allowRename, allowRecall, allowFiles;

  /// Highest strip fader position, in the main mix. Sends are not limited.
  final double maxFader;

  /// Mix buses whose level and mute are open although masters are not.
  final Set<int> ownMixes;

  /// Mixes and effects without a strip that may be fed, by destination key.
  /// Null when the host sets no limit or, being older, does not say.
  final Set<String>? destinations;

  /// As [ownMixes], for mixes without a strip.
  final Set<String> ownDestinations;

  bool get hasOwnMix => ownMixes.isNotEmpty || ownDestinations.isNotEmpty;

  /// Only an explicit null allow-list means all strips. An incomplete or
  /// unrecognized projection must not grant permissions.
  static ClientPolicy? read(Map<String, dynamic> frame) {
    final role = frame['role'];
    final strips = frame['allowed_strips'];
    final cap = frame['max_fader'];
    // An older host sends no right of its own. Do not assume it for a
    // musician.
    final mainFaders = frame['allow_main_faders'] ?? role != 'musician';
    if (!const {'admin', 'engineer', 'musician'}.contains(role) ||
        !frame.containsKey('allowed_strips') ||
        strips != null &&
            (strips is! List ||
                strips.length > 65536 ||
                strips.any((ch) => ch is! int || ch < 0 || ch > 65535)) ||
        frame['allow_main'] is! bool ||
        mainFaders is! bool ||
        frame['allow_rename'] is! bool ||
        frame['allow_recall'] is! bool ||
        frame['allow_files'] is! bool ||
        cap is! num ||
        !cap.isFinite ||
        cap < 0 ||
        cap > 1) {
      return pending;
    }
    final policy = ClientPolicy._(
      role as String,
      strips == null ? null : Set<int>.unmodifiable(strips.cast<int>()),
      frame['allow_main'] as bool,
      mainFaders,
      frame['allow_rename'] as bool,
      frame['allow_recall'] as bool,
      frame['allow_files'] as bool,
      cap.toDouble(),
      Set<int>.unmodifiable(
        (frame['own_mixes'] as List? ?? const []).whereType<int>(),
      ),
      switch (frame['destinations']) {
        final List keys => Set<String>.unmodifiable(keys.whereType<String>()),
        _ => null,
      },
      Set<String>.unmodifiable(
        (frame['own_destinations'] as List? ?? const []).whereType<String>(),
      ),
    );
    // Unrestricted admin and legacy connections share the normal hot path.
    return policy.role == 'admin' &&
            policy.allowedStrips == null &&
            policy.allowMain &&
            policy.allowMainFaders &&
            policy.allowRename &&
            policy.allowRecall &&
            policy.allowFiles &&
            policy.maxFader == 1
        ? null
        : policy;
  }

  bool sameAs(ClientPolicy? other) =>
      other != null &&
      role == other.role &&
      allowMain == other.allowMain &&
      allowMainFaders == other.allowMainFaders &&
      allowRename == other.allowRename &&
      allowRecall == other.allowRecall &&
      allowFiles == other.allowFiles &&
      maxFader == other.maxFader &&
      ownMixes.length == other.ownMixes.length &&
      ownMixes.containsAll(other.ownMixes) &&
      destinations?.length == other.destinations?.length &&
      (destinations?.containsAll(other.destinations ?? const {}) ?? true) &&
      ownDestinations.length == other.ownDestinations.length &&
      ownDestinations.containsAll(other.ownDestinations) &&
      allowedStrips?.length == other.allowedStrips?.length &&
      (allowedStrips == null ||
          allowedStrips!.containsAll(other.allowedStrips!));

  bool get waiting => role.isEmpty;

  bool get allowsSharedChanges =>
      (role == 'admin' || role == 'engineer') &&
      allowedStrips == null &&
      allowMain && allowRecall && allowRename && maxFader == 1;

  bool allowsStrip(int ch) => allowedStrips?.contains(ch) ?? true;

  /// Whether the channels themselves are open, such as mute, gain and EQ.
  /// Who was given a mix of their own changes the levels in that mix only.
  bool get allowsChannels => role != 'musician' || !hasOwnMix;

  /// Whether any channel can be soloed.
  bool get allowsSolo => allowsChannels && allowedStrips?.isEmpty != true;

  /// Whether the inputs of the channels can be chosen.
  bool get allowsPatching => role != 'musician';

  bool allowsFader(Object? value) => allowMainFaders && allowsUnmuteAt(value);

  /// Unmuting exposes a level the strip already has. It needs no right to
  /// move the fader, only a level within the limit.
  bool allowsUnmuteAt(Object? value) =>
      value is num && value.isFinite && value >= 0 && value <= maxFader;

  /// Whether this device sees the mix and changes nothing.
  bool get viewOnly =>
      !waiting && allowedStrips?.isEmpty == true && !allowMain && !allowRecall;

  /// [level] writes a fader position as the fader does.
  String summary(String Function(double fader) level) {
    if (waiting) return 'Loading access';
    if (viewOnly) return 'View only';
    return [
      role[0].toUpperCase() + role.substring(1),
      if (allowedStrips case final strips?)
        '${strips.length} ${strips.length == 1 ? 'strip' : 'strips'}',
      if (!allowMainFaders)
        'Main faders locked'
      else if (maxFader < 1)
        'Main mix limit ${level(maxFader)}',
    ].join(' · ');
  }
}
