part of 'app_store.dart';

// Channel names, colors, icons and link edits with acknowledgement tracking.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreAppearanceContract {
  Map<
      String,
      ({
        ChannelNameTarget target,
        String field,
        Object value,
        double deadline,
        Completer<String?> done
      })> get _appearanceEdits;
  Map<String, String> get _nameEditValues;
  Map<String, double> get _nameEditDeadlines;
  String? _appearanceEditError(ChannelNameTarget target, String field);
  void _finishAppearanceEdit(String key, String? error);
  void _finishNameEdit(String key, String? error);
  void _failNameEdits(String message);
  Map<String, Completer<String?>> get _nameEdits;
}

mixin _AppStoreAppearance on _AppStoreContext {
  @override
  final Map<
      String,
      ({
        ChannelNameTarget target,
        String field,
        Object value,
        double deadline,
        Completer<String?> done
      })> _appearanceEdits = {};
  @override
  final Map<String, Completer<String?>> _nameEdits = {};
  @override
  final Map<String, String> _nameEditValues = {};
  @override
  final Map<String, double> _nameEditDeadlines = {};

  @override
  ChannelNameTarget? captureNameTarget([int? channel]) {
    final ch = _canonicalParamChannel(channel ?? _channel, 'name');
    if (ch == null) return null;
    for (final strip in engine.strips) {
      if (strip.ch != ch) continue;
      final rawName = ps.optimisticValue(_maps, ch, 'name');
      final family = _presetFamily(ch);
      final first = family?['first'];
      final count = family?['count'];
      final prefix = family?['name_prefix'];
      final index = first is num ? ch - first.toInt() + 1 : ch + 1;
      final String? label;
      if (family?['kind'] == 'in') {
        label = 'Channel $index';
      } else if (family?['kind'] == 'bus') {
        label = 'Bus $index';
      } else if (count == 1 && family?['label'] is String) {
        label = family!['label'] as String;
      } else {
        label = prefix is String && prefix.isNotEmpty ? '$prefix $index' : null;
      }
      final target = ChannelNameTarget(
        engine.session,
        ch,
        strip.key,
        rawName is String ? rawName : null,
        accessEpoch: controlAccessEpoch,
        label: label,
        compactLabel: family?['kind'] == 'in' ? '$index' : null,
        iconScope: PrefsService.instance.channelIcons?.scope(engine.driver),
      );
      return target;
    }
    return null;
  }

  @override
  ({Object context, bool paired})? channelEditContext(
      ChannelNameTarget target, String field) {
    final fields = _linkedEditFields(field);
    if (fields == null ||
        engine.session != target.session ||
        target.accessEpoch != controlAccessEpoch ||
        !engine.strips.any(
            (s) => s.ch == target.channel && s.key == target.key)) {
      return null;
    }
    return _linkedEdit(target.channel, field, fields)?.identity;
  }

  @override
  bool canChange(ChannelNameTarget target, String field) {
    if (!engine.connected ||
        !engine.capsReady ||
        engine.clientPolicy?.waiting == true) {
      return true;
    }
    // Mute on the strip can be the one of the open mix.
    if (field == 'mute') return !controlLocked(target.channel, field);
    if (!_accessParamAllowed(target.channel, field, lasting: true)) {
      return false;
    }
    return switch (field) {
      // An icon can be kept in the app alone.
      'icon' => PrefsService.instance.channelIcons != null,
      'link' =>
        linkPartnerForChannel(target) != null &&
            _stripParamApplies(target.channel, field) &&
            engine.parameterMetadata[field]?['kind'] == 'bool',
      _ => _stripParamApplies(target.channel, field),
    };
  }

  @override
  String? nameEditError(ChannelNameTarget target) {
    if (!engine.connected || engine.session != target.session) {
      return 'Connection changed or lost. Reopen this editor.';
    }
    if (target.accessEpoch != null &&
        target.accessEpoch != controlAccessEpoch) {
      return 'Local access changed. Reopen this editor.';
    }
    if (!_accessParamAllowed(target.channel, 'name')) {
      return 'Channel identity is limited on this device.';
    }
    final holder = engine.locks[target.channel];
    if (holder != null && holder != engine.clientId) {
      return 'This channel is locked by another controller.';
    }
    if (!engine.capsReady || !engine.supportedParams.contains('name')) {
      return 'Channel naming is unavailable on this connection.';
    }
    if (target.name == null ||
        ps.optimisticValue(_maps, target.channel, 'name') is! String ||
        !engine.valueKnown(target.channel, 'name') ||
        !engine.strips
            .any((s) => s.ch == target.channel && s.key == target.key)) {
      return 'The channel name is not available. Reopen the name editor.';
    }
    if (_linkedEditFields('name') != null) {
      if (_maps.confirmed[target.channel]?['name'] != target.name) {
        return 'Name changed. Reopen this editor.';
      }
      if (channelEditContext(target, 'name') == null) {
        return 'Waiting for the strip name.';
      }
    }
    return null;
  }

  @override
  List<ChannelColorChoice> colorsForChannel(ChannelNameTarget target) =>
      channelColorChoices(engine.parameterMetadata['color']);

  @override
  double? colorForChannel(ChannelNameTarget target) {
    final value = ps.optimisticValue(_maps, target.channel, 'color');
    return value is num && value.isFinite ? value.toDouble() : null;
  }

  @override
  ChannelColorChoice? channelColorChoice(int channel) {
    final value = ps.optimisticValue(_maps, channel, 'color');
    return channelColorChoices(engine.parameterMetadata['color'])
        .where((c) => value is num && (c.value - value).abs() < .0001)
        .firstOrNull;
  }

  List<ChannelIconChoice> _nativeIcons(ChannelNameTarget target) =>
      channelIconChoices(engine.parameterMetadata['icon']);

  @override
  ChannelIconSelection iconForChannel(ChannelNameTarget target) =>
      PrefsService.instance.channelIcons
          ?.selection(engine.driver, target.key) ??
      const ChannelIconSelection.followProvider();

  @override
  List<ChannelIconSelection> get importedChannelIcons =>
      PrefsService.instance.channelIcons?.imported ?? const [];

  @override
  ResolvedChannelIcon resolveChannelIcon(ChannelNameTarget target,
      [ChannelIconSelection? selection]) {
    final selected = selection ?? iconForChannel(target);
    if (selected.kind == ChannelIconKind.imported) {
      final repository = PrefsService.instance.channelIcons;
      final exists = repository?.imageExists(selected.id) == true;
      return ResolvedChannelIcon(selected,
          imagePath: exists ? repository?.imagePath(selected.id) : null,
          reason: exists
              ? 'OpenFader only'
              : 'The imported image is missing on this device.');
    }
    if (selected.kind == ChannelIconKind.catalog) {
      return ResolvedChannelIcon(selected,
          reason: openFaderIcon(selected.id) == null
              ? 'This saved OpenFader icon is unavailable in this version.'
              : null);
    }
    if (selected.kind == ChannelIconKind.none) {
      return ResolvedChannelIcon(selected);
    }
    final value = ps.optimisticValue(_maps, target.channel, 'icon');
    final choices = _nativeIcons(target)
        .where((c) => value is num && c.value == value)
        .toList();
    if (engine.supportedParams.contains('icon') &&
        engine.valueKnown(target.channel, 'icon') &&
        choices.length == 1) {
      final symbol = choices.single.symbol;
      if (symbol == 'none') {
        return const ResolvedChannelIcon(ChannelIconSelection.none());
      }
      if (openFaderIcon(symbol) != null) {
        return ResolvedChannelIcon(ChannelIconSelection.catalog(symbol));
      }
    }
    return ResolvedChannelIcon(const ChannelIconSelection.followProvider(),
        reason: PrefsService.instance.channelIcons?.error ??
            (engine.supportedParams.contains('icon')
                ? 'The mixer icon has no available OpenFader mapping.'
                : 'This mixer has no icons of its own. Choose an OpenFader icon.'));
  }

  @override
  int? linkPartnerForChannel(ChannelNameTarget target) {
    for (final pair in engine.stereoPairs) {
      if (pair.contains(target.channel)) {
        return pair.first == target.channel ? pair.last : pair.first;
      }
    }
    return null;
  }

  @override
  bool? linkedForChannel(ChannelNameTarget target) {
    final value = ps.optimisticValue(_maps, target.channel, 'link');
    return value is bool ? value : null;
  }

  @override
  String? linkEditError(ChannelNameTarget target) =>
      _appearanceEditError(target, 'link');

  @override
  Future<String?> linkChannel(ChannelNameTarget target, bool linked) =>
      reviewsInputLinks
          ? Future.value('Review the pair first.')
          : _appearanceChannel(target, 'link', linked);

  Iterable<double> _appearanceChoices(ChannelNameTarget target, String field) =>
      field == 'icon'
          ? _nativeIcons(target).map((c) => c.value)
          : colorsForChannel(target).map((c) => c.value);

  @override
  String? colorEditError(ChannelNameTarget target) =>
      _appearanceEditError(target, 'color') ??
      (_linkedEditFields('color')?.contains('name') == true &&
              _maps.confirmed[target.channel]?['name'] != target.name
          ? 'Name changed. Reopen this editor.'
          : null) ??
      (_linkedEditFields('color') != null &&
              channelEditContext(target, 'color') == null
          ? 'Color unavailable. Check the linked strip.'
          : null);
  @override
  String? iconEditError(ChannelNameTarget target) {
    final repository = PrefsService.instance.channelIcons;
    if (repository == null) {
      return 'Icon storage is unavailable on this device.';
    }
    if (repository.error != null) return repository.error;
    if (!engine.connected || engine.session != target.session) {
      return 'Connection changed or lost. Reopen this editor.';
    }
    if (target.accessEpoch != null &&
        target.accessEpoch != controlAccessEpoch) {
      return 'Local access changed. Reopen this editor.';
    }
    if (!_accessParamAllowed(target.channel, 'icon')) {
      return 'Channel identity is limited on this device.';
    }
    if (!engine.connected ||
        engine.session != target.session ||
        target.iconScope != repository.scope(engine.driver) ||
        !engine.strips
            .any((s) => s.ch == target.channel && s.key == target.key)) {
      return 'Connection or workspace changed. Reopen the icon editor.';
    }
    return null;
  }

  double? _nativeIconValue(
      ChannelNameTarget target, ChannelIconSelection value) {
    final symbol = value.kind == ChannelIconKind.none
        ? 'none'
        : value.kind == ChannelIconKind.catalog
            ? value.id
            : null;
    if (symbol == null || (symbol != 'none' && openFaderIcon(symbol) == null)) {
      return null;
    }
    final mappings =
        _nativeIcons(target).where((c) => c.symbol == symbol).toList();
    if (mappings.length != 1) return null;
    final native = mappings.single.value;
    // Ambiguous native → canonical mappings are not safe to write either.
    return _nativeIcons(target).where((c) => c.value == native).length == 1
        ? native
        : null;
  }

  @override
  String? nativeIconEditError(
      ChannelNameTarget target, ChannelIconSelection value) {
    final local = iconEditError(target);
    if (local != null) return local;
    if (_nativeIconValue(target, value) == null) {
      return 'OpenFader icon only. The mixer has no match for it.';
    }
    if (!_stripParamApplies(target.channel, 'icon')) {
      return 'OpenFader icon only. This strip has no mixer icons.';
    }
    return _appearanceEditError(target, 'icon');
  }

  @override
  String? _appearanceEditError(ChannelNameTarget target, String field) {
    if (!engine.connected || engine.session != target.session) {
      return 'Connection changed or lost. Reopen this editor.';
    }
    if (target.accessEpoch != null &&
        target.accessEpoch != controlAccessEpoch) {
      return 'Local access changed. Reopen this editor.';
    }
    if (!_accessParamAllowed(target.channel, field)) {
      return 'This control is limited on this device.';
    }
    if (!engine.connected ||
        engine.session != target.session ||
        !engine.strips
            .any((s) => s.ch == target.channel && s.key == target.key)) {
      return 'Connection changed or lost. Reopen the $field editor.';
    }
    final holder = engine.locks[target.channel];
    if (holder != null && holder != engine.clientId) {
      return 'This channel is locked by another controller.';
    }
    if (!engine.capsReady ||
        !engine.supportedParams.contains(field) ||
        !engine.valueKnown(target.channel, field) ||
        (field == 'link'
            ? engine.locks.containsKey(linkPartnerForChannel(target)) ||
                linkedForChannel(target) == null ||
                (engine.parameterMetadata[field]?['kind']) != 'bool'
            : _appearanceChoices(target, field).isEmpty) ||
        _presetEditingBlocked(target.channel, field)) {
      return field == 'link'
          ? 'Stereo linking is unavailable on this connection.'
          : 'Channel ${field}s are unavailable on this connection.';
    }
    return null;
  }

  @override
  void _finishAppearanceEdit(String key, String? error) {
    final edit = _appearanceEdits.remove(key);
    if (edit == null) return;
    _maps.pending.remove(key);
    edit.done.complete(error);
  }

  @override
  bool? followsSourceName(ChannelNameTarget target) {
    final leaf = _providerLeaf(engine, 'provider:source_link');
    if (!engine.connected ||
        engine.session != target.session ||
        !engine.strips
            .any((s) => s.ch == target.channel && s.key == target.key) ||
        !_stripParamApplies(target.channel, leaf)) {
      return null;
    }
    final value = ps.optimisticValue(_maps, target.channel, leaf);
    return value is bool ? value : null;
  }

  @override
  bool canFollowSourceName(ChannelNameTarget target) {
    final holder = engine.locks[target.channel];
    return followsSourceName(target) != null &&
        (target.accessEpoch == null ||
            target.accessEpoch == controlAccessEpoch) &&
        (holder == null || holder == engine.clientId) &&
        _accessParamAllowed(target.channel,
            _providerLeaf(engine, 'provider:source_link'));
  }

  @override
  void followSourceName(ChannelNameTarget target, bool follow) {
    if (!canFollowSourceName(target)) return;
    final leaf = _providerLeaf(engine, 'provider:source_link');
    ps.noteOptimistic(_maps, target.channel, leaf, follow, _nowMs());
    _send(Cmds.param(target.channel, leaf, follow));
    notifyListeners();
  }

  @override
  Future<String?> colorChannel(ChannelNameTarget target, double value) =>
      _appearanceChannel(target, 'color', value);
  @override
  Future<ChannelIconEditResult> iconChannel(
      ChannelNameTarget target, ChannelIconSelection value,
      {bool syncNative = false}) async {
    final error = iconEditError(target);
    if (error != null) return ChannelIconEditResult(false, error);
    final repository = PrefsService.instance.channelIcons!;
    if (value.kind == ChannelIconKind.catalog &&
        openFaderIcon(value.id) == null) {
      return const ChannelIconEditResult(
          false, 'Choose an available OpenFader icon.');
    }
    if (value.kind == ChannelIconKind.imported &&
        !repository.imageExists(value.id)) {
      return const ChannelIconEditResult(
          false, 'The imported image is missing. Import it again.');
    }
    final driver = engine.driver, before = iconForChannel(target);
    try {
      await repository.save(driver, target.key, value,
          isCurrent: () => iconEditError(target) == null);
    } catch (failure) {
      return ChannelIconEditResult(false, 'Could not save the icon. ${plainError(failure)}');
    }
    if (before != value) _noteUndoIcon(target.channel, before);
    _invalidateDerived();
    notifyListeners();
    if (!syncNative) {
      return ChannelIconEditResult(
          true,
          value.kind == ChannelIconKind.followProvider
              ? 'Saved on this device. Using the mixer icon when mapped.'
              : 'Saved on this device, OpenFader only.');
    }
    final nativeError = nativeIconEditError(target, value);
    if (nativeError != null) {
      return ChannelIconEditResult(
          true, 'Saved on this device. Mixer unchanged: $nativeError',
          native: ChannelIconNativeOutcome.unavailable);
    }
    final failure = await _appearanceChannel(
        target, 'icon', _nativeIconValue(target, value)!);
    return ChannelIconEditResult(
        true,
        failure == null
            ? 'Saved on this device. The mixer accepted the icon but has not confirmed it.'
            : 'Saved on this device. Mixer result: ${plainError(failure)}',
        native: failure == null
            ? ChannelIconNativeOutcome.accepted
            : ChannelIconNativeOutcome.failed);
  }

  @override
  Future<ChannelIconSelection> importChannelIcon(
      ChannelNameTarget target, Uint8List bytes) async {
    final error = iconEditError(target);
    if (error != null) throw StateError(error);
    return PrefsService.instance.channelIcons!
        .importImage(bytes, isCurrent: () => iconEditError(target) == null);
  }

  @override
  Future<void> removeUnusedChannelIcon(
      ChannelNameTarget target, ChannelIconSelection selection) async {
    final error = iconEditError(target);
    if (error != null) throw StateError(error);
    if (selection.kind != ChannelIconKind.imported || selection.id == null) {
      throw ArgumentError('Only imported images can be removed.');
    }
    await PrefsService.instance.channelIcons!.removeUnusedImage(selection.id!,
        isCurrent: () => iconEditError(target) == null);
    notifyListeners();
  }

  Future<String?> _appearanceChannel(
    ChannelNameTarget target,
    String field,
    Object value,
  ) async {
    final error = field == 'color'
        ? colorEditError(target)
        : _appearanceEditError(target, field);
    if (error != null) return error;
    if (field == 'link'
        ? value is! bool
        : value is! double ||
              !value.isFinite ||
              !_appearanceChoices(target, field).contains(value)) {
      return 'Choose from the $field choices provided by this mixer.';
    }
    final relationship = _paramOutputContext(target.channel, field);
    final key = ps.pendingKey(target.channel, field);
    if (_appearanceEdits.containsKey(key) || _maps.pending.containsKey(key)) {
      return 'A $field change is already pending.';
    }
    final fields = _linkedEditFields(field);
    final guard =
        fields == null ? null : _linkedEdit(target.channel, field, fields);
    if (fields != null && guard == null) {
      return 'Strip changed. Review the $field setting.';
    }
    final done = Completer<String?>();
    _appearanceEdits[key] = (
      target: target,
      field: field,
      value: value,
      // Linking copies a complete shared channel state through multiple
      // acknowledged writes; it needs a longer receipt budget than a swatch.
      deadline: _nowMs() + (field == 'link' ? 90000 : ps.confirmTimeoutMs),
      done: done,
    );
    if (guard == null) {
      ps.noteOptimistic(_maps, target.channel, field, value, _nowMs());
    }
    final command = guard == null
        ? Cmds.param(
            target.channel,
            field,
            value,
            relationship: relationship?.relationship,
          )
        : Cmds.paramGuarded(
            target.channel,
            field,
            value,
            guard.expected,
            relationship: relationship?.relationship,
          );
    unawaited(
      Future<void>.sync(() => _command(_clientId, command)).then(
        (_) {},
        onError: (Object e) {
          if (identical(_appearanceEdits[key]?.done, done)) {
            _finishAppearanceEdit(key, 'Could not send channel $field. ${plainError(e)}');
          }
        },
      ),
    );
    notifyListeners();
    return done.future;
  }

  @override
  void _finishNameEdit(String key, String? error) {
    final edit = _nameEdits.remove(key);
    if (edit == null) return;
    _nameEditValues.remove(key);
    _nameEditDeadlines.remove(key);
    _maps.pending.remove(key);
    edit.complete(error);
  }

  @override
  void _failNameEdits(String message) {
    for (final key in _appearanceEdits.keys.toList()) {
      _finishAppearanceEdit(
          key,
          message.replaceAll(
              'name editor', '${_appearanceEdits[key]!.field} editor'));
    }
    for (final key in _nameEdits.keys.toList()) {
      _finishNameEdit(key, message);
    }
  }

  @override
  bool nameCanBeEmpty(ChannelNameTarget target) =>
      parameterTextRules(engine.parameterMetadata['name'])?['allow_empty'] ==
      true;

  @override
  int? get nameByteLimit {
    final limit =
        parameterTextRules(engine.parameterMetadata['name'])?['max_utf8_bytes'];
    return limit is num && limit.isFinite && limit > 0 ? limit.floor() : null;
  }

  @override
  Future<String?> renameChannel(ChannelNameTarget target, String name) async {
    final unavailable = nameEditError(target);
    if (unavailable != null) return unavailable;
    final rules = parameterTextRules(engine.parameterMetadata['name']);
    if (!nameCanBeEmpty(target) && name.trim().isEmpty) {
      return 'Enter a name.';
    }
    if (name.runes.any(
      (r) => r < 32 || (r >= 127 && r <= 159) || (r >= 0xd800 && r <= 0xdfff),
    )) {
      return 'Use a name without hidden or unusual characters.';
    }
    final maxBytes = nameByteLimit;
    if (maxBytes != null && utf8.encode(name).length > maxBytes) {
      return 'This name is too long for this mixer. Try a shorter name.';
    }
    if (rules?['allow_edge_whitespace'] == false && name != name.trim()) {
      return 'Remove spaces at the beginning or end of the name.';
    }
    final current = ps.optimisticValue(_maps, target.channel, 'name');
    if (name == current) return 'The channel already has this name.';
    final relationship = _paramOutputContext(target.channel, 'name');
    final key = ps.pendingKey(target.channel, 'name');
    if (_maps.pending.containsKey(key) || _nameEdits.containsKey(key)) {
      return 'A name change is already pending.';
    }
    final fields = _linkedEditFields('name');
    final guard =
        fields == null ? null : _linkedEdit(target.channel, 'name', fields);
    if (fields != null && (guard == null || guard.observed != target.name)) {
      return 'Name changed. Reopen this editor.';
    }
    final done = Completer<String?>();
    _nameEdits[key] = done;
    _nameEditValues[key] = name;
    _nameEditDeadlines[key] = _nowMs() + ps.confirmTimeoutMs;
    if (guard == null) {
      ps.noteOptimistic(_maps, target.channel, 'name', name, _nowMs());
    }
    final command = guard == null
        ? Cmds.param(
            target.channel,
            'name',
            name,
            relationship: relationship?.relationship,
          )
        : Cmds.paramGuarded(
            target.channel,
            'name',
            name,
            guard.expected,
            relationship: relationship?.relationship,
          );
    unawaited(
      Future<void>.sync(() => _command(_clientId, command)).then(
        (_) {},
        onError: (Object e) {
          // A late transport failure must not cancel a newer edit of this channel.
          if (identical(_nameEdits[key], done)) {
            _finishNameEdit(key, 'Could not rename channel. ${plainError(e)}');
          }
        },
      ),
    );
    return done.future;
  }
}
