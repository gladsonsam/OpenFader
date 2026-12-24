/// Provider-owned output authority, keyed by stable destination identities.
enum OutputRelationshipState { unlinked, linked, unknown }

class OutputRelationship {
  final int epoch;
  final String id;
  final String label;
  final List<String> members;
  final OutputRelationshipState state;
  final Map<String, String> canonical;

  /// Send settings that have no value of their own now, with the reason. They
  /// change only together with [revision].
  final Map<String, String> unavailableSends;
  final int generation;
  final int revision;
  final String? unavailableReason;

  const OutputRelationship._(
    this.epoch,
    this.id,
    this.label,
    this.members,
    this.state,
    this.canonical,
    this.unavailableSends,
    this.generation,
    this.revision,
    this.unavailableReason,
  );

  /// Only the exact requested family may supply an alias. No flag/name inference.
  String? canonicalTarget(String target, String family) {
    if (!members.contains(target)) return null;
    return switch (state) {
      OutputRelationshipState.unlinked => target,
      OutputRelationshipState.unknown => null,
      OutputRelationshipState.linked => canonical[family],
    };
  }

  /// How the outputs are linked, comparable between two connections. Null
  /// until the mixer has said it.
  String? get link => state == OutputRelationshipState.unknown
      ? null
      : [
          id,
          state.name,
          ...members,
          for (final family in canonical.keys.toList()..sort())
            '$family=${canonical[family]}',
        ].join('\n');

  static String _text(Object? value, int limit) {
    if (value is! String ||
        value.isEmpty ||
        value.length > limit ||
        value.trim() != value ||
        value.runes.any((r) => r < 32 || r == 127)) {
      throw const FormatException('Invalid output relationship text');
    }
    return value;
  }

  static int _revision(Object? value) {
    if (value is! int || value < 0) {
      throw const FormatException('Invalid output relationship revision');
    }
    return value;
  }

  /// Reject the entire domain on duplicate IDs, overlapping members or bad data.
  /// The caller supplies an empty list when the field is absent.
  static List<OutputRelationship> parseList(int epoch, Object? raw) {
    if (raw is! List || epoch < 0) {
      throw const FormatException('Invalid output relationships');
    }
    final relationships = <OutputRelationship>[];
    final ids = <String>{};
    final targets = <String>{};
    for (final row in raw) {
      if (row is! Map) {
        throw const FormatException('Invalid output relationship');
      }
      final id = _text(row['id'], 128);
      final label = _text(row['label'], 256);
      final rawMembers = row['members'];
      final rawCanonical = row['canonical'];
      if (!ids.add(id) ||
          rawMembers is! List ||
          rawMembers.length != 2 ||
          rawCanonical is! Map) {
        throw const FormatException('Invalid output relationship domain');
      }
      final members = [for (final member in rawMembers) _text(member, 256)];
      if (members.any((member) => !targets.add(member))) {
        throw const FormatException('Overlapping output relationships');
      }
      final state = switch (row['state']) {
        'unlinked' => OutputRelationshipState.unlinked,
        'linked' => OutputRelationshipState.linked,
        'unknown' => OutputRelationshipState.unknown,
        _ => throw const FormatException('Invalid output relationship state'),
      };
      final canonical = <String, String>{};
      for (final entry in rawCanonical.entries) {
        final family = _text(entry.key, 128);
        final target = _text(entry.value, 256);
        if (!members.contains(target)) {
          throw const FormatException('Invalid output relationship authority');
        }
        canonical[family] = target;
      }
      if (state != OutputRelationshipState.linked && canonical.isNotEmpty) {
        throw const FormatException('Unexpected output relationship authority');
      }
      final rawSends = row['unavailable_sends'] ?? const {};
      if (rawSends is! Map) {
        throw const FormatException('Invalid output relationship sends');
      }
      final unavailableSends = {
        for (final entry in rawSends.entries)
          _text(entry.key, 128): _text(entry.value, 1024),
      };
      final reason = row['unavailable_reason'];
      relationships.add(
        OutputRelationship._(
          epoch,
          id,
          label,
          List.unmodifiable(members),
          state,
          Map.unmodifiable(canonical),
          Map.unmodifiable(unavailableSends),
          _revision(row['generation']),
          _revision(row['revision']),
          reason == null ? null : _text(reason, 1024),
        ),
      );
    }
    return List.unmodifiable(relationships);
  }

  @override
  bool operator ==(Object other) =>
      other is OutputRelationship &&
      epoch == other.epoch &&
      id == other.id &&
      label == other.label &&
      members.length == other.members.length &&
      Iterable.generate(members.length)
          .every((i) => members[i] == other.members[i]) &&
      state == other.state &&
      canonical.length == other.canonical.length &&
      canonical.entries.every((e) => other.canonical[e.key] == e.value) &&
      generation == other.generation &&
      revision == other.revision &&
      unavailableReason == other.unavailableReason;

  @override
  int get hashCode => Object.hash(
    epoch,
    id,
    label,
    Object.hashAll(members),
    state,
    Object.hashAllUnordered(
      canonical.entries.map((e) => Object.hash(e.key, e.value)),
    ),
    generation,
    revision,
    unavailableReason,
  );
}
