import 'package:material_ui/material_ui.dart';

import '../../core/monitor_group.dart';
import '../../ui/console.dart';
import '../../widgets/inline_feedback.dart';
import '../controller.dart';
import '../design.dart';

Future<void> showMonitorGroups(
  BuildContext context,
  MixerController controller,
  MonitorGroupMenu menu,
) async {
  final store = controller.store;
  if (!store.monitorGroupsCurrent(menu)) return;
  final result = await showDialog<MonitorGroup>(
    context: context,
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

class MonitorSpillBar extends StatelessWidget {
  final MixerController controller;
  final MonitorSpill spill;
  const MonitorSpillBar(this.controller, this.spill, {super.key});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Material(
      color: palette.selected,
      child: Row(
        children: [
          Expanded(
            child: InkWell(
              onTap: () => showMonitorGroups(context, controller, spill.menu),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 11,
                ),
                child: Row(
                  children: [
                    Icon(Icons.groups_outlined, size: 20, color: palette.accent),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        '${spill.group.name} · ${spill.menu.levelKeys(spill.group.strips).length}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: mixerType(
                          context,
                          15,
                          color: palette.text,
                          weight: FontWeight.w600,
                        ),
                      ),
                    ),
                    Text(
                      spill.menu.title,
                      style: mixerType(context, 12, color: palette.accent),
                    ),
                  ],
                ),
              ),
            ),
          ),
          IconButton(
            tooltip: 'Exit spill',
            onPressed: controller.endSpill,
            icon: const Icon(Icons.close, size: 20),
          ),
        ],
      ),
    );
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
        ? 460.0
        : (220.0 +
                  42 * menu.levelKeys(group?.strips ?? const []).length +
                  (message != null ? 44 : 0))
              .clamp(300.0, 460.0);
    return PopScope(
      canPop: !moving && !saving,
      child: Dialog(
        insetPadding: const EdgeInsets.all(14),
        backgroundColor: colors.panel,
        shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
        clipBehavior: Clip.antiAlias,
        child: LayoutBuilder(
          builder: (context, bounds) => SingleChildScrollView(
            child: SizedBox(
              width: 404,
              height: bounds.maxHeight.clamp(300.0, height).toDouble(),
              child: Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.only(left: 14, right: 4),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            '$title · ${menu.title}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: mixerType(
                              context,
                              16,
                              weight: FontWeight.w600,
                            ),
                          ),
                        ),
                        if (!editor)
                          IconButton(
                            tooltip: 'New group',
                            onPressed: current && !busy && !fine
                                ? () => _edit(null)
                                : null,
                            icon: const Icon(Icons.add, size: 21),
                          ),
                        IconButton(
                          tooltip: moving
                              ? 'Stop group move'
                              : editor
                              ? 'Cancel'
                              : 'Close',
                          onPressed: saving || stopping ? null : _back,
                          icon: Icon(
                            moving ? Icons.stop_circle_outlined : Icons.close,
                            size: 21,
                          ),
                        ),
                      ],
                    ),
                  ),
                  SizedBox(
                    height: 2,
                    child: busy
                        ? LinearProgressIndicator(color: colors.accent)
                        : null,
                  ),
                  if (message != null)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(12, 5, 12, 4),
                      child: Semantics(
                        liveRegion: true,
                        child: Text(
                          message!,
                          maxLines: 3,
                          overflow: TextOverflow.ellipsis,
                          style: mixerType(context, 13, color: colors.amber),
                        ),
                      ),
                    ),
                  if (editor)
                    ..._editor(colors)
                  else if (group != null)
                    ..._controls(colors),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _editor(ConsolePalette colors) {
    final keys = menu.levelKeys([...menu.identities.keys, ...selected]);
    final enabled = current && !busy;
    return [
      Padding(
        padding: const EdgeInsets.fromLTRB(12, 7, 12, 5),
        child: TextField(
          controller: name,
          enabled: enabled,
          maxLength: 48,
          textInputAction: TextInputAction.done,
          decoration: const InputDecoration(
            hintText: 'Group name',
            counterText: '',
            isDense: true,
          ),
        ),
      ),
      Expanded(
        child: ListView.builder(
          padding: const EdgeInsets.symmetric(horizontal: 8),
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
            final label = menu.label(key);
            return Semantics(
              checked: checked,
              mixed: scope.length > 1 ? partial : null,
              enabled: editable,
              child: InkWell(
                borderRadius: AppDesign.radius,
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
                child: SizedBox(
                  height: 44,
                  child: Row(
                    children: [
                      const SizedBox(width: 8),
                      Icon(
                        checked
                            ? Icons.check_circle
                            : partial
                            ? Icons.indeterminate_check_box
                            : Icons.radio_button_unchecked,
                        size: 20,
                        color: checked ? colors.accent : colors.mutedText,
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: mixerType(
                            context,
                            14,
                            color: available ? colors.text : colors.mutedText,
                          ),
                        ),
                      ),
                      if (scope.length > 1)
                        Icon(
                          Icons.link,
                          size: 17,
                          color: available ? colors.accent : colors.mutedText,
                          semanticLabel: 'Linked',
                        ),
                      if (!available)
                        Icon(
                          Icons.lock_outline,
                          size: 17,
                          color: colors.mutedText,
                          semanticLabel: 'Unavailable',
                        ),
                      const SizedBox(width: 8),
                    ],
                  ),
                ),
              ),
            );
          },
        ),
      ),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
        child: Row(
          children: [
            if (editing != null)
              if (deleting)
                TextButton(
                  onPressed: enabled ? () => _save(remove: true) : null,
                  child: Text(
                    'Delete group',
                    style: TextStyle(color: colors.mute),
                  ),
                )
              else
                IconButton(
                  tooltip: 'Delete group',
                  onPressed: enabled
                      ? () => setState(() => deleting = true)
                      : null,
                  icon: const Icon(Icons.delete_outline, size: 20),
                ),
            const Spacer(),
            if (deleting)
              TextButton(
                onPressed: () => setState(() => deleting = false),
                child: const Text('Keep'),
              )
            else
              ValueListenableBuilder<TextEditingValue>(
                valueListenable: name,
                builder: (context, value, _) => FilledButton(
                  onPressed:
                      enabled &&
                          value.text.trim().isNotEmpty &&
                          selected.isNotEmpty &&
                          menu.complete(selected) &&
                          selected.every(
                            (k) =>
                                menu.identities.containsKey(k) &&
                                !blocked.contains(k),
                          )
                      ? () => _save()
                      : null,
                  child: Text('Save · ${menu.levelKeys(selected).length}'),
                ),
              ),
          ],
        ),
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
      Padding(
        padding: const EdgeInsets.only(left: 14, right: 4),
        child: Row(
          children: [
            Expanded(
              child: DropdownButton<String>(
                isExpanded: true,
                value: target.id,
                items: [
                  for (final item in groups)
                    DropdownMenuItem(
                      value: item.id,
                      child: Text(
                        '${item.name} · ${menu.levelKeys(item.strips).length}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: mixerType(context, 15),
                      ),
                    ),
                ],
                onChanged: enabled
                    ? (id) {
                        if (id != null && id != target.id) {
                          _read(groups.firstWhere((g) => g.id == id));
                        }
                      }
                    : null,
              ),
            ),
            IconButton(
              tooltip: 'Edit group',
              onPressed: enabled ? () => _edit(target) : null,
              icon: const Icon(Icons.edit_outlined, size: 19),
            ),
            IconButton(
              tooltip: 'Refresh levels',
              onPressed: enabled ? () => _read(target) : null,
              icon: const Icon(Icons.refresh, size: 20),
            ),
          ],
        ),
      ),
      if (fresh == null)
        const Spacer()
      else ...[
        ValueListenableBuilder<double>(
          key: ObjectKey(fresh),
          valueListenable: offset,
          builder: (context, delta, _) =>
              _slider(fresh, delta, current && !busy, colors),
        ),
        Expanded(
          child: ListView.builder(
            itemCount: levels.length,
            padding: const EdgeInsets.symmetric(horizontal: 14),
            itemBuilder: (context, i) => ValueListenableBuilder<double>(
              valueListenable: offset,
              builder: (context, delta, _) => _member(
                [for (final key in menu.levelScope(levels[i])) byKey[key]!],
                delta,
                colors,
              ),
            ),
          ),
        ),
      ],
      Padding(
        padding: const EdgeInsets.fromLTRB(12, 6, 12, 10),
        child: SizedBox(
          width: double.infinity,
          child: TextButton.icon(
            onPressed: enabled && fresh != null
                ? () => Navigator.pop(context, target)
                : null,
            icon: const Icon(Icons.groups_outlined, size: 20),
            label: const Text('Spill'),
          ),
        ),
      ),
    ];
  }

  Widget _slider(
    MonitorGroupCapture fresh,
    double delta,
    bool enabled,
    ConsolePalette colors,
  ) {
    final steps = fresh.offsets;
    final active = enabled && steps.length > 1;
    final index = steps.indexOf(delta);
    final text = '${_db(delta, signed: true)} dB';
    if (fine) {
      // Step only between offsets every active member can represent.
      // Preview the entire group, then send one guarded move on acceptance.
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6),
        child: Row(
          children: [
            IconButton(
              tooltip: 'Cancel adjustment',
              onPressed: () {
                offset.value = 0;
                setState(() => fine = false);
              },
              icon: const Icon(Icons.undo),
            ),
            IconButton(
              tooltip: 'Lower one step',
              onPressed: active && index > 0
                  ? () => offset.value = steps[index - 1]
                  : null,
              icon: const Icon(Icons.remove),
            ),
            Expanded(
              child: Semantics(
                liveRegion: true,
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
            IconButton(
              tooltip: 'Raise one step',
              onPressed: active && index >= 0 && index + 1 < steps.length
                  ? () => offset.value = steps[index + 1]
                  : null,
              icon: const Icon(Icons.add),
            ),
            IconButton(
              tooltip: 'Apply $text',
              color: colors.accent,
              onPressed: active && delta != 0
                  ? () => _move(fresh, delta)
                  : null,
              icon: const Icon(Icons.check),
            ),
          ],
        ),
      );
    }
    return Row(
      children: [
        Expanded(
          child: Semantics(
            label: '${fresh.group.name} relative level',
            hint: 'Release to apply',
            child: Slider(
              min: 0,
              max: (steps.length - 1).toDouble(),
              value: index.clamp(0, steps.length - 1).toDouble(),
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
        SizedBox(
          width: 90,
          child: Tooltip(
            message: 'Fine adjustment',
            child: TextButton(
              onPressed: active ? () => setState(() => fine = true) : null,
              child: FittedBox(
                fit: BoxFit.scaleDown,
                child: Text(
                  text,
                  style: mixerType(
                    context,
                    14,
                    color: active ? colors.accent : colors.mutedText,
                    weight: FontWeight.w600,
                  ),
                ),
              ),
            ),
          ),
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
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Column(
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  label,
                  style: mixerType(context, 14),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (muted.isNotEmpty && muted.length != members.length)
                Text(
                  muted.map((m) => menu.identities[m.key] ?? m.key).join(' + '),
                  style: mixerType(context, 12, color: colors.mute),
                ),
              if (muted.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: Icon(
                    Icons.volume_off_outlined,
                    size: 15,
                    color: colors.mute,
                    semanticLabel: 'Muted',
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
