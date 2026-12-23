import 'package:material_ui/material_ui.dart';

import '../../core/monitor_group.dart';
import '../../ui/console.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../design.dart';
import 'group_move.dart';

Future<void> showMonitorGroups(
  BuildContext context,
  MixerController controller,
  MonitorGroupMenu menu,
) async {
  final store = controller.store;
  if (!store.monitorGroupsCurrent(menu)) return;
  final result = await showConsoleDialog<MonitorGroup>(context,
    barrierDismissible: false,
    builder: (_) => _Groups(store, menu, controller.spill?.group.id),
  );
  store.closeMonitorGroups(menu);
  if (context.mounted &&
      result != null &&
      !controller.startSpill((menu: menu, group: result))) {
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
    store.addListener(_scope);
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
            : 'Member unavailable. Refresh the group.';
      }
    });
  }

  @override
  void dispose() {
    store.removeListener(_scope);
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
    final next = [...groups];
    final index = next.indexWhere((g) => g.id == editing?.id);
    MonitorGroup? target;
    if (remove) {
      if (index < 0) return;
      next.removeAt(index);
      target = next.firstOrNull;
    } else {
      target = MonitorGroup(
        id: editing?.id ?? DateTime.now().microsecondsSinceEpoch.toString(),
        name: name.text.trim(),
        strips: selected.toList(),
      );
      if (index < 0) {
        next.add(target);
      } else {
        next[index] = target;
      }
    }
    setState(() {
      saving = true;
      message = null;
    });
    try {
      await store.saveMonitorGroups(menu, next);
      if (!mounted || !current) return;
      setState(() {
        groups = next;
        saving = false;
        editor = false;
        group = target;
        deleting = false;
      });
      if (target == null) {
        _edit(null);
      } else {
        await _read(target);
      }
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
        ? 500.0
        : (296.0 +
                  42 * menu.levelKeys(group?.strips ?? const []).length +
                  (message != null ? 56 : 0))
              .clamp(380.0, 540.0);
    return PopScope(
      canPop: !moving && !saving,
      child: ConsolePanelFrame(
        title: title,
        maxWidth: 404,
        height: height,
        child: ConsolePanelBody(
          title: ConsolePanelTitle(
              '$title · ${menu.title}',
              busy: busy,
              actions: [
                if (!editor)
                  ConsoleIconButton(
                    label: 'New group',
                    onPressed: current && !busy && !fine
                        ? () => _edit(null)
                        : null,
                    child: const Icon(Icons.add),
                  ),
              ],
              end: ConsoleIconButton(
                label: moving
                    ? 'Stop group move'
                    : editor
                    ? 'Cancel'
                    : 'Close',
                onPressed: saving || stopping ? null : _back,
                child: Icon(moving ? Icons.stop_circle_outlined : Icons.close),
              ),
            ),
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
      ),
    );
  }

  /// Stands right above the keys, so only the list gives way to it.
  Widget? get _note => switch (message) {
    final text? => ConsolePanelNote(text, tone: ConsoleTextTone.warning),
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
      ConsoleSections(children: [ConsoleFieldRow(
        label: 'Name',
        hint: 'Group name',
        controller: name,
        enabled: enabled,
        maxLength: 48,
      )]),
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
      ConsoleKeys(
        columns: editing == null ? 1 : 2,
        children: [
          if (editing != null)
            ConsoleKey(
                label: deleting ? 'Keep' : 'Delete',
                expand: true,
                height: AppDesign.controlHeight,
                foreground: deleting ? null : colors.readable(colors.mute),
                onPressed: enabled
                    ? () => setState(() => deleting = !deleting)
                    : null,
              ),
          deleting
                ? ConsoleKey(
                    label: 'Delete group',
                    expand: true,
                    height: AppDesign.controlHeight,
                    foreground: colors.readable(colors.mute),
                    onPressed: enabled ? () => _save(remove: true) : null,
                  )
                : ValueListenableBuilder<TextEditingValue>(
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
                        label: selected.isEmpty
                            ? 'Save'
                            : 'Save · ${menu.levelKeys(selected).length}',
                        expand: true,
                        height: AppDesign.controlHeight,
                        onPressed: enabled && reason == null
                            ? () => _save()
                            : null,
                        unavailableReason: enabled ? reason : null,
                      );
                    },
                  ),
        ],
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
      Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: ConsoleSelect<String>(
              expand: true,
              maxWidth: double.infinity,
              label: 'Group',
              value: target.id,
              options: [
                for (final item in groups)
                  (
                    item.id,
                    '${item.name} · ${menu.levelKeys(item.strips).length}',
                  ),
              ],
              onChanged: enabled
                  ? (id) {
                      if (id != target.id) {
                        _read(groups.firstWhere((g) => g.id == id));
                      }
                    }
                  : null,
            ),
          ),
          ConsoleIconButton(
            label: 'Edit group',
            filled: true,
            onPressed: enabled ? () => _edit(target) : null,
            child: const Icon(Icons.edit_outlined, size: AppDesign.iconSize),
          ),
          ConsoleIconButton(
            label: 'Refresh levels',
            filled: true,
            onPressed: enabled ? () => _read(target) : null,
            child: const Icon(Icons.refresh, size: AppDesign.iconSize),
          ),
        ],
      ),
      ConsolePanelList(
        itemCount: levels.length,
        itemBuilder: (context, i) => ValueListenableBuilder<double>(
          valueListenable: offset,
          builder: (context, delta, _) => _member(
            levels[i],
            [
              if (fresh != null)
                for (final key in menu.levelScope(levels[i])) byKey[key]!,
            ],
            delta,
            colors,
          ),
        ),
      ),
      // In its place from the start, and in use once the levels are read.
      ValueListenableBuilder<double>(
        key: ObjectKey(fresh),
        valueListenable: offset,
        builder: (context, delta, _) =>
            _slider(fresh, delta, current && !busy, colors),
      ),
      ?_note,
      ConsoleKeys(columns: 1, children: [ConsoleKey(
        label: 'Spill',
        icon: Icons.groups_outlined,
        expand: true,
        height: AppDesign.controlHeight,
        onPressed: enabled && fresh != null
            ? () => Navigator.pop(context, target)
            : null,
      )]),
    ];
  }

  Widget _slider(
    MonitorGroupCapture? fresh,
    double delta,
    bool enabled,
    ConsolePalette colors,
  ) {
    final steps = fresh?.offsets ?? const <double>[0];
    final active = enabled && fresh != null && steps.length > 1;
    final index = steps.indexOf(delta);
    final text = '${_db(delta, signed: true)} dB';
    if (fine && fresh != null) {
      // Step only between offsets every active member can represent.
      // Preview the entire group, then send one guarded move on acceptance.
      return GroupMove(
        children: [
          ConsoleIconButton(
            label: 'Cancel adjustment',
            filled: true,
            onPressed: () {
              offset.value = 0;
              setState(() => fine = false);
            },
            child: const Icon(Icons.undo, size: AppDesign.iconSize),
          ),
          ConsoleIconButton(
            label: 'Lower one step',
            filled: true,
            onPressed: active && index > 0
                ? () => offset.value = steps[index - 1]
                : null,
            child: const Icon(Icons.remove, size: AppDesign.iconSize),
          ),
          Expanded(
            child: Semantics(
              liveRegion: true,
              child: Center(
                child: FittedBox(
                  fit: BoxFit.scaleDown,
                  child: Text(
                    text,
                    style: mixerType(
                      context,
                      16,
                      color: colors.accent,
                      weight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ),
          ),
          ConsoleIconButton(
            label: 'Raise one step',
            filled: true,
            onPressed: active && index >= 0 && index + 1 < steps.length
                ? () => offset.value = steps[index + 1]
                : null,
            child: const Icon(Icons.add, size: AppDesign.iconSize),
          ),
          ConsoleIconButton(
            label: 'Apply $text',
            filled: true,
            onPressed: active && delta != 0 ? () => _move(fresh, delta) : null,
            child: Icon(
              Icons.check,
              size: AppDesign.iconSize,
              color: colors.accent,
            ),
          ),
        ],
      );
    }
    return GroupMove(
      children: [
        Expanded(
          child: Semantics(
            label: '${group!.name} relative level',
            hint: 'Release to apply',
            child: Slider(
              min: 0,
              max: fresh == null ? 1 : (steps.length - 1).toDouble(),
              value: fresh == null
                  ? .5
                  : index.clamp(0, steps.length - 1).toDouble(),
              divisions: steps.length > 1 ? steps.length - 1 : null,
              allowedInteraction: SliderInteraction.slideThumb,
              semanticFormatterCallback: (v) =>
                  '${_db(steps[v.round()], signed: true)} dB',
              onChanged: active ? (v) => offset.value = steps[v.round()] : null,
              onChangeEnd: active
                  ? (v) => _move(fresh, steps[v.round()])
                  : null,
            ),
          ),
        ),
        ConsoleKey(
          label: text,
          semanticLabel: 'Fine adjustment, $text',
          width: AppDesign.touchTarget * 2 + AppDesign.spaceSm,
          foreground: active ? colors.accent : colors.mutedText,
          onPressed: active ? () => setState(() => fine = true) : null,
        ),
      ],
    );
  }

  /// Without [members] while they are read.
  Widget _member(
    String key,
    List<MonitorGroupMember> members,
    double delta,
    ConsolePalette colors,
  ) {
    final known = members.firstOrNull?.db;
    final db = known == null ? null : known + delta;
    final label = menu.label(
      key,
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
                  muted.map((m) => menu.identities[m.key] ?? m.key).join(' + '),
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
              Text(
                members.isEmpty ? '–' : '${_db(db)} dB',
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
              backgroundColor: colors.control,
            ),
          ),
        ],
      ),
    );
  }
}
