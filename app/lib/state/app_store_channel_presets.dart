part of 'app_store.dart';

const _channelPresets = ChannelPresetLibrary();

/// Keep only the provider's live identity and permission witnesses for the
/// duration of this picker. These fields are excluded from device storage.
String _channelWitness(Map<String, dynamic> snapshot) {
  final context = snapshot['engine_context'];
  final pair = snapshot['pair'];
  return jsonEncode([
    snapshot['generation'],
    snapshot['losses'],
    snapshot['identity'],
    snapshot['links'],
    pair?['identity'],
    pair?['shared'],
    context['epoch'],
    context['policy_revision'],
    context['pair'],
    context['review'],
  ]);
}

typedef _ChannelRead = ({ChannelPresetScope scope, String witness});

/// The same signed-off selection and saved record must survive every step.
/// Retain a complete read-only baseline for unselected and independent fields.
class _ChannelPresetReview {
  final void Function() check;
  final Future<void> Function() recheckSaved;
  final _ChannelProcessingCopy Function(Map<String, dynamic>) materialize;

  const _ChannelPresetReview(this.check, this.recheckSaved, this.materialize);

  void verifyStep(
    Map<String, dynamic> before,
    Map<String, dynamic> after,
    String field,
    Object value,
  ) {
    check();
    void compare(Map old, Map fresh, bool changed) {
      final expected = {
        for (final row in old['rows'] as List) row['id']: row['value'],
        if (changed) field: value,
      };
      for (final row in fresh['rows'] as List) {
        if (expected.remove(row['id']) != row['value']) {
          throw StateError('The channel was changed meanwhile. Check it.');
        }
      }
      if (expected.isNotEmpty) {
        throw StateError('The mixer has not sent all settings. Try again.');
      }
    }

    if (_channelWitness(after) != _channelWitness(before) ||
        jsonEncode(after['domain']) != jsonEncode(before['domain']) ||
        jsonEncode(after['engine_context']) !=
            jsonEncode(before['engine_context'])) {
      throw StateError('The channel settings changed. Open this again.');
    }
    compare(before, after, true);
    if (before['pair'] case final Map pair) {
      compare(
        pair,
        after['pair'] as Map,
        (pair['shared'] as List).contains(field),
      );
    }
  }
}

mixin _AppStoreChannelPresets
    on _AppStoreContext, _AppStoreMixCopy, _AppStorePresets {
  ChannelPresetMenu? _presetMenu;
  _ChannelRead? _presetRead;
  Object? _presetOwner;

  Object? get _currentChannelOwner {
    final owner = _mixScope;
    if (!_monitorForeground ||
        owner == null ||
        _presetDisposed ||
        _transportError.isNotEmpty ||
        !engine.channelProcessingGuard) {
      return null;
    }
    return (
      owner,
      _monitorVisibility,
      _presetGeneration,
      _inputCatalogueRevision,
      engine.linkIp,
      engine.model,
    );
  }

  @override
  bool channelPresetsCurrent(ChannelPresetMenu menu) =>
      identical(_presetMenu, menu) &&
      _presetOwner != null &&
      _presetOwner == _currentChannelOwner &&
      _channelProcessingReady(menu.target) == null;

  @override
  bool channelPresetReviewCurrent(ChannelProcessingPaste proposal) {
    final plan = _channelPlans[proposal];
    final preset = plan?.preset;
    if (plan == null || preset == null) return false;
    try {
      preset.check();
    } on StateError {
      return false;
    }
    // Stop offering an obsolete action as soon as a peer edit arrives.
    // Dispatch still checks the provider's complete revision history.
    bool current(Map block) {
      final ch = block['ch'] as int;
      final values = _maps.confirmed[ch];
      final verified = _presetVerifiedFields[ch];
      for (final row in block['rows'] as List) {
        final id = row['id'] as String;
        final now = values?[id];
        final prior = row['value'];
        if (verified?.contains(id) != true || ps.isPending(_maps, ch, id)) {
          return false;
        }
        if (now == prior) continue;
        final number = SendReceipt.number(now);
        if (number == null || number != SendReceipt.number(prior)) return false;
      }
      return true;
    }

    final pair = plan.snapshot['pair'];
    return current(plan.snapshot) && (pair == null || current(pair as Map));
  }

  _ChannelRead _requireMenu(ChannelPresetMenu menu, [int? ticket]) {
    if (ticket != null && ticket != _channelPresetTicket ||
        !channelPresetsCurrent(menu)) {
      throw StateError('Channel changed. Reopen presets.');
    }
    return _presetRead!;
  }

  _ChannelRead _readChannelBlock(
    ChannelProcessingTarget target,
    Map<String, dynamic> snapshot, [
    _ChannelRead? baseline,
  ]) {
    final selected = target.blocks.first;
    _validateInputSnapshot(selected, snapshot, processing: true);
    final context = snapshot['engine_context'];
    final grant = context is Map
        ? context[snapshot.containsKey('pair') ? 'pair' : 'review']
        : null;
    if (grant is! Map ||
        grant['writer'] != engine.clientId ||
        context['epoch'] != engine.syncEpoch ||
        context['policy_revision'] is! int ||
        snapshot['generation'] is! int) {
      throw StateError('The channel changed. Open this again.');
    }
    final ChannelPresetScope scope;
    try {
      scope = ChannelPresetScope.fromSnapshot(
        selected,
        snapshot,
        _channelProcessingFields(selected),
      );
    } on FormatException {
      throw StateError('Channel presets unavailable.');
    }
    final witness = _channelWitness(snapshot);
    if (baseline != null &&
        (witness != baseline.witness || !scope.matches(baseline.scope))) {
      throw StateError('Channel changed. Reopen presets.');
    }
    _validateChannelProcessingValues(target, scope.values);
    return (scope: scope, witness: witness);
  }

  Future<_ChannelRead> _captureChannelBlock(
    ChannelProcessingTarget target,
    void Function() check, [
    _ChannelRead? baseline,
  ]) async {
    final recall = _beginChannelProcessing(target);
    try {
      check();
      final snapshot = await _inputProcessorStep(recall);
      check();
      return _readChannelBlock(target, snapshot, baseline);
    } finally {
      _endChannelProcessing(recall);
    }
  }

  @override
  Future<ChannelPresetMenu> openChannelPresets(
    ChannelProcessingTarget target,
  ) async {
    final owner = _currentChannelOwner;
    final error = _channelProcessingError(target);
    if (owner == null || error != null) {
      throw StateError(error ?? 'Channel presets unavailable.');
    }
    final ticket = ++_channelPresetTicket;
    _presetMenu = null;
    _presetOwner = null;
    _presetRead = null;
    void check() {
      if (ticket != _channelPresetTicket ||
          owner != _currentChannelOwner ||
          _channelProcessingReady(target) != null) {
        throw StateError('Channel changed. Reopen presets.');
      }
    }

    final read = await _captureChannelBlock(target, check);
    check();
    _presetOwner = owner;
    _presetRead = read;
    return _presetMenu = ChannelPresetMenu(target, read.scope.segments);
  }

  @override
  void closeChannelPresets(ChannelPresetMenu menu) {
    if (!identical(menu, _presetMenu)) return;
    _presetMenu = null;
    _presetOwner = null;
    _presetRead = null;
    _cancelChannelProcessing();
  }

  Future<T> _channelStorage<T>(Future<T> Function() action) async {
    try {
      return await action();
    } on FormatException {
      throw StateError('Could not read channel presets.');
    }
  }

  @override
  Future<PresetList<SavedChannelPreset>> channelPresets(
    ChannelPresetMenu menu,
  ) async {
    final ticket = _channelPresetTicket;
    _requireMenu(menu, ticket);
    final items = await _channelStorage(_channelPresets.load);
    final read = _requireMenu(menu, ticket);
    return presetsThatFit(
      items.reversed,
      fits: read.scope.fits,
      sameMixer: (item) => item.driver == read.scope.driver,
    );
  }

  int _beginChannelOperation(
    ChannelPresetMenu menu, [
    SavedChannelPreset? item,
  ]) {
    final read = _requireMenu(menu);
    if (_channelRecall != null) throw StateError('Wait until the channel is read.');
    if (item != null && !read.scope.fits(item)) {
      throw StateError('Incompatible preset.');
    }
    return ++_channelPresetTicket;
  }

  @override
  Future<void> saveChannelPreset(
    ChannelPresetMenu menu,
    String name,
    Set<ChannelSegment> segments,
  ) async {
    final chosen = Set<ChannelSegment>.unmodifiable(segments);
    final error = validateChannelPresetName(name);
    if (error != null) throw StateError(error);
    if (chosen.isEmpty || !menu.segments.containsAll(chosen)) {
      throw StateError('Select available processing.');
    }
    final ticket = _beginChannelOperation(menu);
    void check() => _requireMenu(menu, ticket);
    final read = await _captureChannelBlock(menu.target, check, _presetRead);
    check();
    final saved = read.scope.capture(name, chosen);
    await _channelStorage(() => _channelPresets.save(saved, check));
    check();
  }

  @override
  Future<void> renameChannelPreset(
    ChannelPresetMenu menu,
    SavedChannelPreset item,
    String name,
  ) async {
    final ticket = _beginChannelOperation(menu, item);
    void check() => _requireMenu(menu, ticket);
    await _channelStorage(() => _channelPresets.rename(item, name, check));
    check();
  }

  @override
  Future<void> deleteChannelPreset(
    ChannelPresetMenu menu,
    SavedChannelPreset item,
  ) async {
    final ticket = _beginChannelOperation(menu, item);
    void check() => _requireMenu(menu, ticket);
    await _channelStorage(() => _channelPresets.delete(item, check));
    check();
  }

  @override
  Future<ChannelProcessingPaste> prepareChannelPreset(
    ChannelPresetMenu menu,
    SavedChannelPreset item,
    Set<ChannelSegment> segments,
  ) async {
    final chosen = Set<ChannelSegment>.unmodifiable(segments);
    if (chosen.isEmpty || !item.segments.containsAll(chosen)) {
      throw StateError('Select available processing.');
    }
    final ticket = _beginChannelOperation(menu, item);
    final revision = _channelPresets.revision;
    final target = menu.target;
    void check() {
      _requireMenu(menu, ticket);
      if (revision != _channelPresets.revision) {
        throw StateError('Preset changed. Review again.');
      }
    }

    Future<void> recheckSaved() async {
      check();
      final records = await _channelStorage(_channelPresets.load);
      check();
      if (!records.any(item.sameRecord)) {
        throw StateError('Preset changed. Review again.');
      }
    }

    _ChannelProcessingCopy materialize(Map<String, dynamic> snapshot) {
      check();
      final current = _readChannelBlock(target, snapshot, _presetRead).scope;
      _validateChannelProcessingValues(
        target,
        current.merge(item, item.segments),
      );
      return _ChannelProcessingCopy(
        item.driver,
        item.family,
        _channelProcessingDomain(target),
        jsonEncode(snapshot['domain']),
        item.name,
        null,
        engine.syncEpoch!,
        current.merge(item, chosen),
      );
    }

    await recheckSaved();
    final proposal = await _prepareChannelProcessingPaste(
      target,
      preset: _ChannelPresetReview(check, recheckSaved, materialize),
    );
    check();
    return proposal;
  }
}
