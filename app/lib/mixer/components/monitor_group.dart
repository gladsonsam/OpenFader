import 'package:material_ui/material_ui.dart';

import '../../core/monitor_group.dart';
import '../../core/plain_key.dart';
import '../../ui/console.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../design.dart';
import 'group_sharing.dart';

Future<void> showMonitorGroups(
  BuildContext context,
  MixerController controller,
  MonitorGroupMenu menu,
) async {
  final store = controller.store;
  if (!store.monitorGroupsCurrent(menu)) return;
  await offerGroupSharing(
    context,
    groups: () => store.monitorGroupsToShare(menu),
    decide: (groups, share) => store.shareMonitorGroups(menu, groups, share: share),
  );
  if (!context.mounted || !store.monitorGroupsCurrent(menu)) return;
  final result = await showConsoleDialog<MonitorGroup>(context,
    barrierDismissible: false,
    builder: (_) => _Groups(store, menu, controller.spill?.id),
  );
  store.closeMonitorGroups(menu);
  if (context.mounted &&
      result != null &&
      !controller.startSpill(MonitorSpill(menu, result))) {
    InlineFeedbackScope.show(context, 'Group changed. Open it again.');
  }
}

class _Groups extends StatefulWidget {
  final MonitorGroupStore store;
  final MonitorGroupMenu menu;
  final String? startId;
  const _Groups(this.store, this.menu, this.startId);

  @override
  State<_Groups> createState() => _GroupsState();
}

class _GroupsState extends State<_Groups> {
  final name = TextEditingController();
  final offset = ValueNotifier<double>(0);
  final selected = <String>{};
  List<MonitorGroup> groups = const [];
  MonitorGroup? group, editing;
  MonitorGroupCapture? capture;
  String? message;
  bool editor = false, deleting = false, fine = false;
  bool loading = false, saving = false, moving = false, stopping = false;
  bool current = true;
  Set<String> blocked = {};

  /// Rows the list of members has shown. They stay while it is open, so that
  /// nothing moves under a finger.
  final _listed = <String>{};
  bool get busy => loading || saving || moving;
  MonitorGroupMenu get menu => widget.menu;
  MonitorGroupStore get store => widget.store;

  @override
  void initState() {
    super.initState();
    store.addListener(_changed);
    _scope();
    if (!current) return;
    try {
      groups = store.monitorGroups(menu);
      group =
          groups.where((g) => g.id == widget.startId).firstOrNull ??
          groups.firstOrNull;
      if (group == null) {
        editor = true;
      } else {
        _read(group!);
      }
    } on MonitorGroupException catch (e) {
      message = e.message;
      current = false;
    }
  }

  void _scope() {
    if (!mounted || !current) return;
    final valid = store.monitorGroupsCurrent(menu);
    final denied = {
      for (final key in menu.identities.keys)
        if (!valid || !store.monitorMemberAvailable(menu, key)) key,
    };
    if (valid &&
        denied.length == blocked.length &&
        blocked.containsAll(denied)) {
      return;
    }
    setState(() {
      current = valid;
      blocked = denied;
      if (!valid || group?.strips.any(denied.contains) == true) {
        capture = null;
        fine = false;
        if (moving) store.stopMonitorMove(menu);
        message = !valid
            ? 'Mix changed. Reopen groups.'
            : 'A channel of the group is missing. Refresh the group.';
      }
    });
  }

  void _changed() {
    _scope();
    _follow();
  }

  /// Another device can change the shared groups while this is open.
  void _follow() {
    if (!mounted || !current || busy) return;
    final List<MonitorGroup> next;
    try {
      next = store.monitorGroups(menu);
    } on MonitorGroupException {
      return;
    }
    if (next.length == groups.length &&
        next.indexed.every((row) => row.$2.matches(groups[row.$1]))) {
      return;
    }
    final before = group;
    final now =
        next.where((g) => g.id == before?.id).firstOrNull ?? next.firstOrNull;
    setState(() {
      groups = next;
      group = now;
    });
    // What is being typed stays. Saving says when that group has changed.
    if (editor || before != null && now?.matches(before) == true) return;
    if (now == null) {
      _edit(null);
    } else {
      _read(now, notice: 'Another device changed the group.');
    }
  }

  /// Gives a group of this device to every device.
  Future<void> _share(MonitorGroup item) async {
    if (busy || !current) return;
    offset.value = 0;
    setState(() {
      saving = true;
      capture = null;
      message = null;
    });
    String? failed;
    try {
      await store.shareMonitorGroups(menu, [item], share: true);
    } on MonitorGroupException catch (e) {
      failed = e.message;
    }
    if (!mounted) return;
    setState(() => saving = false);
    if (current) _load(item.id, notice: failed);
  }

  /// Shows the groups as they are now, with the levels of one of them.
  void _load(String? id, {String? notice}) {
    try {
      final next = store.monitorGroups(menu);
      final target =
          next.where((g) => g.id == id).firstOrNull ?? next.firstOrNull;
      setState(() {
        groups = next;
        group = target;
        editor = false;
        deleting = false;
      });
      if (target == null) {
        _edit(null);
      } else {
        _read(target, notice: notice);
      }
    } on MonitorGroupException catch (e) {
      setState(() => message = e.message);
    }
  }

  @override
  void dispose() {
    store.removeListener(_changed);
    name.dispose();
    offset.dispose();
    super.dispose();
  }

  Future<void> _read(MonitorGroup target, {String? notice}) async {
    if (busy || !current) return;
    offset.value = 0;
    setState(() {
      group = target;
      fine = false;
      loading = true;
      capture = null;
      message = notice;
    });
    try {
      final fresh = await store.captureMonitorGroup(menu, target);
      if (!mounted || !current) return;
      setState(() {
        capture = fresh;
        message = notice ?? fresh.message;
      });
      fresh.expired?.then((_) {
        if (!mounted || !current || busy || !identical(capture, fresh)) return;
        // Renew an idle display. A pending gesture never transfers to a new
        // baseline, even if the desk now reports identical levels.
        final reviewing = fine || offset.value != 0;
        _read(target, notice: reviewing ? 'Review expired.' : message);
      });
    } on MonitorGroupException catch (e) {
      if (mounted) setState(() => message = notice ?? e.message);
    } finally {
      if (mounted) setState(() => loading = false);
      _follow();
    }
  }

  void _edit(MonitorGroup? target) {
    if (busy || !current) return;
    store.closeMonitorGroups(menu);
    setState(() {
      editor = true;
      fine = false;
      editing = target;
      _listed.clear();
      name.text = target?.name ?? '';
      selected
        ..clear()
        ..addAll(target?.strips ?? const []);
      deleting = false;
      capture = null;
      message = null;
    });
  }

  Future<void> _save({bool remove = false}) async {
    if (busy || !current) return;
    final before = editing;
    if (remove && before == null) return;
    final target = remove
        ? before!
        : MonitorGroup(
            id: before?.id ?? DateTime.now().microsecondsSinceEpoch.toString(),
            name: name.text.trim(),
            strips: selected.toList(),
          );
    setState(() {
      saving = true;
      message = null;
    });
    try {
      await store.saveMonitorGroup(
        menu,
        target,
        before: before,
        remove: remove,
      );
      if (!mounted) return;
      setState(() => saving = false);
      if (current) _load(remove ? null : target.id);
    } on MonitorGroupException catch (e) {
      if (mounted) {
        setState(() {
          saving = false;
          message = e.message;
        });
      }
    }
  }

  Future<void> _move(MonitorGroupCapture baseline, double amount) async {
    if (busy || !current || !identical(baseline, capture) || amount == 0) {
      return;
    }
    setState(() {
      moving = true;
      fine = false;
      message = null;
    });
    String? notice;
    try {
      await store.moveMonitorGroup(baseline, amount);
    } on MonitorGroupException catch (e) {
      notice = e.message;
    }
    if (!mounted) return;
    setState(() {
      moving = false;
      stopping = false;
      capture = null;
      message = notice;
    });
    // Always rebase from observed sends. Failed or stale moves are never replayed.
    if (current) await _read(baseline.group, notice: notice);
  }

  void _back() {
    if (moving) {
      setState(() => stopping = true);
      store.stopMonitorMove(menu);
    } else if (editor && current && group != null) {
      setState(() => editor = false);
      _read(group!);
    } else {
      Navigator.pop(context);
    }
  }

  String _db(double? db, {bool signed = false}) {
    if (db == null) return '−∞';
    final value = db.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '');
    return signed && db > 0 ? '+$value' : value;
  }

  @override
  Widget build(BuildContext context) {
    final colors = ConsolePalette.of(context);
    final title = editor
        ? (editing == null ? 'New group' : 'Edit group')
        : 'Groups';
    final height = editor
        ? 520.0
        : (290.0 +
                  52 * menu.levelKeys(group?.strips ?? const []).length +
                  (fine ? AppDesign.touchTarget * 2 : 0) +
                  (message != null ? 56 : 0))
              .clamp(360.0, 560.0);
    return PopScope(
      canPop: !moving && !saving,
      child: ConsoleToolPanel(
        title: '$title · ${menu.title}',
        maxWidth: 404,
        height: height,
        leastHeight: AppDesign.touchTarget * (editor ? 7 : fine ? 11 : 9),
        busy: busy,
        end: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (group case final target?
                when current &&
                    !busy &&
                    !editor &&
                    !fine &&
                    store.isUnsharedMonitorGroup(menu, target))
              ConsoleMoreKey(
                actions: [
                  shareGroupAction(
                    () => _share(target),
                    allowed: store.mayShareMonitorGroups(menu),
                  ),
                ],
              ),
            ConsoleIconButton(
              label: moving
                  ? 'Stop group move'
                  : editor
                  ? 'Cancel'
                  : 'Close',
              onPressed: saving || stopping ? null : _back,
              child: Icon(moving ? Icons.stop_circle_outlined : Icons.close),
            ),
          ],
        ),
        keys: editor
            ? _editorKeys(colors)
            : group != null
            ? _groupKeys()
            : const [],
        children: [
          if (editor)
            ..._editor(colors)
          else if (group != null)
            ..._controls(colors)
          else ...[
            ?_note,
            const Expanded(child: SizedBox.expand()),
          ],
        ],
      ),
    );
  }

  /// Stands right above the keys, so only the list gives way to it.
  Widget? get _note => switch (message) {
    final text? => ConsoleSections(
      children: [ConsolePanelNote(text, tone: ConsoleTextTone.warning)],
    ),
    null => null,
  };

  List<Widget> _editor(ConsolePalette colors) {
    // A channel that cannot join is left out, unless it is in the group.
    final keys = [
      for (final key in menu.levelKeys([...menu.identities.keys, ...selected]))
        if (_listed.contains(key) ||
            menu.levelScope(key).any(selected.contains) ||
            menu.levelScope(key).every(
              (k) => menu.identities.containsKey(k) && !blocked.contains(k),
            ))
          key,
    ];
    _listed.addAll(keys);
    final enabled = current && !busy;
    return [
      ConsoleSections(
        children: [
          ConsoleFieldRow(
            label: 'Name',
            hint: 'Group name',
            controller: name,
            enabled: enabled,
            maxLength: 48,
          ),
        ],
      ),
      ConsolePanelList(
            itemCount: keys.length,
            itemBuilder: (context, index) {
              final key = keys[index];
              final scope = menu.levelScope(key);
              final checked = scope.every(selected.contains);
              final partial = !checked && scope.any(selected.contains);
              final available = scope.every(
                (k) => menu.identities.containsKey(k) && !blocked.contains(k),
              );
              final editable = enabled && (available || checked || partial);
              return ConsoleCheckRow(
                label: menu.label(key),
                checked: partial ? null : checked,
                icon: available ? null : Icons.remove_circle_outline,
                iconColor: available ? null : colors.amber,
                onTap: editable
                    ? () => setState(() {
                        if (checked || !available) {
                          selected.removeAll(scope);
                        } else {
                          selected.addAll(scope);
                        }
                        deleting = false;
                        message = null;
                      })
                    : null,
                marks: [
                  if (scope.length > 1)
                    Icon(
                      Icons.link,
                      size: AppDesign.iconSize,
                      color: available ? colors.accent : colors.mutedText,
                      semanticLabel: 'Linked',
                    ),
                  if (!available && (checked || partial))
                    Icon(
                      Icons.remove_circle_outline,
                      size: AppDesign.iconSize,
                      color: colors.amber,
                      semanticLabel: 'Not available, remove',
                    ),
                ],
              );
            },
      ),
      ?_note,
    ];
  }

  List<Widget> _editorKeys(ConsolePalette colors) {
    final enabled = current && !busy;
    return [
      if (editing != null)
        ConsoleKey(
          expand: true,
          label: deleting ? 'Keep' : 'Delete',
          foreground: deleting ? null : colors.readable(colors.mute),
          onPressed: enabled
              ? () => setState(() => deleting = !deleting)
              : null,
        ),
      if (deleting)
        ConsoleKey(
          expand: true,
          label: 'Delete group',
          foreground: colors.readable(colors.mute),
          onPressed: enabled ? () => _save(remove: true) : null,
        )
      else
        ValueListenableBuilder<TextEditingValue>(
          valueListenable: name,
          builder: (context, value, _) {
            final reason = value.text.trim().isEmpty
                ? 'Name the group first'
                : selected.isEmpty
                ? 'Choose channels first'
                : !menu.complete(selected) ||
                      selected.any(
                        (k) =>
                            !menu.identities.containsKey(k) ||
                            blocked.contains(k),
                      )
                ? 'A chosen channel is not available'
                : null;
            return ConsoleKey(
              expand: true,
              label: selected.isEmpty
                  ? 'Save'
                  : 'Save · ${menu.levelKeys(selected).length}',
              on: true,
              tone: ConsoleKeyTone.accent,
              onPressed: enabled && reason == null ? () => _save() : null,
              unavailableReason: enabled ? reason : null,
            );
          },
        ),
    ];
  }

  List<Widget> _controls(ConsolePalette colors) {
    final target = group!;
    final fresh = capture;
    final levels = menu.levelKeys(target.strips);
    final byKey = {
      for (final member in fresh?.members ?? const <MonitorGroupMember>[])
        member.key: member,
    };
    final enabled = current && !busy && !fine;
    return [
      ConsoleSections(
        children: [
          ConsoleSectionBody(
            children: [
              Builder(
                builder: (anchor) => ConsoleChoiceRow(
                  label: 'Group',
                  value: '${target.name} · ${levels.length}',
                  onTap: enabled ? () => _choose(anchor, target) : null,
                ),
              ),
              if (fresh == null && busy)
                _heldSlider(target)
              else if (fresh != null && fresh.offsets.length > 1)
                ValueListenableBuilder<double>(
                  key: ObjectKey(fresh),
                  valueListenable: offset,
                  builder: (context, delta, _) =>
                      _slider(fresh, delta, current && !busy),
                ),
            ],
          ),
        ],
      ),
      if (fresh == null)
        const Expanded(child: SizedBox.expand())
      else
        ConsolePanelList(
            itemCount: levels.length,
            itemBuilder: (context, i) => ValueListenableBuilder<double>(
              valueListenable: offset,
              builder: (context, delta, _) => _member(
                [for (final key in menu.levelScope(levels[i])) byKey[key]!],
                delta,
                colors,
              ),
            ),
      ),
      ?_note,
    ];
  }

  Future<void> _choose(BuildContext anchor, MonitorGroup now) async {
    final id = await showAnchoredMenu<String>(anchor, [
      for (final item in groups)
        CheckedPopupMenuItem(
          value: item.id,
          checked: item.id == now.id,
          child: Text(
            '${item.name} · ${menu.levelKeys(item.strips).length}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (!mounted || id == null || !identical(group, now) || id == now.id) {
      return;
    }
    final next = groups.where((g) => g.id == id).firstOrNull;
    if (next != null && !fine) await _read(next);
  }

  List<Widget> _groupKeys() {
    final target = group!;
    final enabled = current && !busy && !fine;
    final mayEdit = store.canEditMonitorGroup(menu, target);
    return [
      if (capture == null && !busy && current)
        ConsoleKey(
          expand: true,
          label: 'Read again',
          onPressed: () => _read(target),
        ),
      ConsoleKey(
        expand: true,
        label: 'Edit',
        semanticLabel: 'Edit group',
        onPressed: enabled && mayEdit ? () => _edit(target) : null,
        unavailableReason: mayEdit ? null : notYourGroups,
      ),
      ConsoleKey(
        expand: true,
        label: 'New',
        semanticLabel: 'New group',
        onPressed: enabled ? () => _edit(null) : null,
      ),
      if (capture != null || busy)
        ConsoleKey(
          expand: true,
          label: 'On faders',
          semanticLabel: 'Show the group on the faders',
          onPressed: enabled && capture != null
              ? () => Navigator.pop(context, target)
              : null,
        ),
    ];
  }

  /// Keeps the place of the slider while the levels are read.
  Widget _heldSlider(MonitorGroup target) => ConsoleSlider(
    headed: true,
    label: 'Level',
    semanticLabel: '${target.name} relative level',
    text: '0 dB',
    format: (_) => '0 dB',
    value: 0,
    min: 0,
    max: 1,
    fillFromStart: true,
    resetEnabled: false,
    enabled: false,
    onFocus: () {},
    onChanged: (_) {},
  );

  Widget _slider(MonitorGroupCapture fresh, double delta, bool enabled) {
    final steps = fresh.offsets;
    final last = steps.length - 1;
    final index = steps.indexOf(delta).clamp(0, last);
    String text(double at) =>
        '${_db(steps[at.round().clamp(0, last)], signed: true)} dB';
    if (!fine) {
      return ValueEntry(
        type: () => setState(() => fine = true),
        child: ConsoleSlider(
          headed: true,
          label: 'Level',
          semanticLabel: '${fresh.group.name} relative level',
          text: text(index.toDouble()),
          format: text,
          value: index.toDouble(),
          min: 0,
          max: last.toDouble(),
          increment: 1 / last,
          fillFromStart: true,
          resetEnabled: false,
          enabled: enabled,
          onFocus: () {},
          onChanged: (v) => offset.value = steps[v.round().clamp(0, last)],
          onChangeEnd: (v) => _move(fresh, steps[v.round().clamp(0, last)]),
        ),
      );
    }
    // Step only between offsets every active member can represent.
    // Preview the entire group, then send one guarded move on acceptance.
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: [
        Semantics(
          liveRegion: true,
          child: ConsoleReadoutRow(
            label: 'Level',
            value: text(index.toDouble()),
          ),
        ),
        ConsoleKeys(
          leastWidth: AppDesign.touchTarget * 1.5,
          children: [
            ConsoleKey(
              expand: true,
              label: 'Lower',
              semanticLabel: 'Lower one step',
              onPressed: enabled && index > 0
                  ? () => offset.value = steps[index - 1]
                  : null,
            ),
            ConsoleKey(
              expand: true,
              label: 'Raise',
              semanticLabel: 'Raise one step',
              onPressed: enabled && index < last
                  ? () => offset.value = steps[index + 1]
                  : null,
            ),
            ConsoleKey(
              expand: true,
              label: 'Cancel',
              semanticLabel: 'Cancel adjustment',
              onPressed: () {
                offset.value = 0;
                setState(() => fine = false);
              },
            ),
            ConsoleKey(
              expand: true,
              label: 'Apply',
              semanticLabel: 'Apply ${text(index.toDouble())}',
              on: true,
              tone: ConsoleKeyTone.accent,
              onPressed: enabled && delta != 0
                  ? () => _move(fresh, delta)
                  : null,
            ),
          ],
        ),
      ],
    );
  }

  Widget _member(
    List<MonitorGroupMember> members,
    double delta,
    ConsolePalette colors,
  ) {
    final member = members.first;
    final db = member.db == null ? null : member.db! + delta;
    final label = menu.label(
      member.key,
      observed: {for (final m in members) m.key: m.name},
    );
    final muted = members.where((m) => m.muted);
    final active = db != null && delta != 0;
    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: AppDesign.spaceMd,
        vertical: AppDesign.spaceSm,
      ),
      child: Column(
        children: [
          Row(
            children: [
              Expanded(
                child: ConsoleShrink(child: Text(
                  label,
                  style: mixerType(context, 14),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                )),
              ),
              if (muted.isNotEmpty && muted.length != members.length)
                Text(
                  muted.map((m) => menu.identities[m.key] ?? plainKey(m.key)).join(' + '),
                  style: mixerType(context, 12, color: colors.readable(colors.mute)),
                ),
              if (muted.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: Icon(
                    Icons.volume_off_outlined,
                    size: 15,
                    color: colors.readable(colors.mute),
                    semanticLabel: 'Muted',
                  ),
                ),
              if (members.any((m) => m.off))
                Padding(
                  padding: const EdgeInsets.only(right: AppDesign.spaceSm),
                  child: Text(
                    'Send off',
                    style: mixerType(context, 12, color: colors.mutedText),
                  ),
                ),
              Text(
                '${_db(db)} dB',
                style: mixerType(
                  context,
                  14,
                  color: active ? colors.accent : colors.text,
                  weight: FontWeight.w600,
                ),
              ),
            ],
          ),
          const SizedBox(height: 5),
          ExcludeSemantics(
            child: LinearProgressIndicator(
              value: db == null
                  ? 0
                  : ((db - menu.minDb) / (menu.maxDb - menu.minDb)).clamp(
                      0.0,
                      1.0,
                    ),
              minHeight: 3,
              color: active ? colors.accent : colors.mutedText,
              backgroundColor: colors.well,
            ),
          ),
        ],
      ),
    );
  }
}
