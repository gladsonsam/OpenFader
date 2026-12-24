import 'package:material_ui/material_ui.dart';

import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';
import 'plugins_presets.dart';

/// Every parameter of one plugin. [place] names the channel it is on.
Future<void> showPluginParameters(
  BuildContext context,
  PluginStore store,
  PluginSlot slot,
  String place,
) => showConsoleDialog<void>(
  context,
  builder: (_) => PluginParameters(store: store, slot: slot, place: place),
);

class PluginParameters extends StatefulWidget {
  final PluginStore store;
  final PluginSlot slot;
  final String place;
  const PluginParameters({
    super.key,
    required this.store,
    required this.slot,
    required this.place,
  });

  @override
  State<PluginParameters> createState() => _PluginParametersState();
}

class _PluginParametersState extends State<PluginParameters> {
  PluginStore get store => widget.store;
  late final PluginParams _params = store.params(widget.slot.id);
  String _query = '';

  /// Fewer than this are found by looking.
  static const _few = 12;

  @override
  void initState() {
    super.initState();
    store.watch(this);
    _params.refused.addListener(_showRefused);
  }

  @override
  void dispose() {
    store.unwatch(this);
    _params.refused.removeListener(_showRefused);
    _params.dispose();
    super.dispose();
  }

  void _showRefused() {
    final message = _params.refused.value;
    if (message == null || !mounted) return;
    showConsoleFeedback(context, message, problem: true);
  }

  Future<void> _remove() async {
    final done = await changePlugins(
      context,
      () => store.remove(widget.slot.id),
    );
    if (done && mounted) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([store, _params]),
    builder: (context, _) {
      // It goes with an undo, or when something else is loaded.
      final slot = store.rack.slot(widget.slot.id);
      return PluginDialog(
        title: widget.slot.plugin.name,
        note: PluginNote(warning: slot?.error, detail: widget.place),
        icons: [
          PluginHistoryKey(store: store),
          if (slot != null) ...[
            ConsoleSwitch(
              label: 'Use ${slot.plugin.name}',
              value: !slot.bypassed,
              onChanged: (on) =>
                  changePlugins(context, () => store.setBypass(slot.id, !on)),
            ),
            if (slot.hasWindow)
              ConsoleIconButton(
                label: slot.windowOpen
                    ? 'Close the window of the plugin'
                    : 'Open the window of the plugin',
                selected: slot.windowOpen,
                onPressed: () => changePlugins(
                  context,
                  () => store.setWindow(slot.id, !slot.windowOpen),
                ),
                child: const Icon(Icons.open_in_new),
              ),
            ConsoleMoreKey(
              label: 'More for ${slot.plugin.name}',
              actions: [
                ConsoleMoreAction(
                  'Presets',
                  Icons.bookmark_border,
                  (_) => showPluginPresets(context, store, slot),
                ),
                if (store.rack.redo != null)
                  ConsoleMoreAction(
                    'Redo',
                    Icons.redo,
                    (_) => changePlugins(context, store.redo),
                  ),
                if (store.rack.chains.any(
                  (chain) => chain.slots.contains(slot) && chain.hangs(slot),
                ))
                  ConsoleMoreAction(
                    'Restart',
                    Icons.refresh,
                    (_) => changePlugins(context, () => store.restart(slot.id)),
                  ),
                ConsoleMoreAction(
                  'Remove',
                  Icons.delete_outline,
                  (_) => _remove(),
                  apart: true,
                ),
              ],
            ),
          ],
        ],
        child: slot == null
            ? const ConsoleStatus(
                label: 'This plugin was removed',
                icon: Icons.extension_off_outlined,
                framed: false,
              )
            : _body(slot),
      );
    },
  );

  Widget _body(PluginSlot slot) {
    if (slot.missing) {
      return const ConsoleStatus(
        label: 'Not installed',
        detail: 'Its settings are kept.',
        icon: Icons.extension_off_outlined,
        framed: false,
      );
    }
    final list = _params.list;
    if (_params.error ?? (slot.loaded ? null : slot.error)
        case final String error) {
      return ConsoleStatus(
        label: 'No parameters to show',
        detail: error,
        icon: Icons.warning_amber_outlined,
        framed: false,
        action: ConsoleKey(
          label: 'Try again',
          onPressed: slot.loaded
              ? _params.retry
              : () => changePlugins(context, () => store.restart(slot.id)),
        ),
      );
    }
    if (list == null || !slot.loaded) {
      return ConsoleStatus(
        label: 'Loading parameters',
        // What it waits for, such as an answer in its own window.
        detail: store.rack.chains
            .where((chain) => chain.slots.contains(slot))
            .firstOrNull
            ?.error,
        icon: Icons.extension_outlined,
        loading: true,
        framed: false,
      );
    }
    if (list.isEmpty) {
      return const ConsoleStatus(
        label: 'This plugin has no parameters',
        icon: Icons.tune_rounded,
        framed: false,
      );
    }
    final searched = list.length > _few;
    final words = searched ? _query.split(' ') : const <String>[];
    final groups = <String, List<PluginParam>>{};
    for (final param in list) {
      final text = '${param.group} ${param.name}'.toLowerCase();
      if (words.every(text.contains)) {
        (groups[param.group] ??= []).add(param);
      }
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        if (searched)
          PluginSearch(
            label: 'Search',
            onChanged: (query) => setState(() => _query = query),
          ),
        Expanded(
          child: ConsoleSections(
            children: [
              Expanded(
                child: groups.isEmpty
                    ? const ConsoleStatus(
                        label: 'Nothing found',
                        icon: Icons.search,
                        framed: false,
                      )
                    : _controls(groups),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _controls(Map<String, List<PluginParam>> groups) => LayoutBuilder(
    builder: (context, box) {
      // Large text needs the whole width sooner.
      final least = MediaQuery.textScalerOf(context)
          .scale(AppDesign.narrowBreakpoint);
      final lanes = box.maxWidth < least ? 1 : 2;
      // Only the rows in sight are built; there can be hundreds.
      return ConsoleMoreBelow(
        surface: ConsolePalette.of(context).well,
        child: CustomScrollView(
          slivers: [
            const SliverToBoxAdapter(
              child: SizedBox(height: AppDesign.spaceSm),
            ),
            for (final MapEntry(key: group, value: params)
                in groups.entries) ...[
              if (groups.length > 1)
                SliverPadding(
                  padding: const EdgeInsets.fromLTRB(
                    AppDesign.spaceMd,
                    AppDesign.spaceMd,
                    AppDesign.spaceMd,
                    0,
                  ),
                  sliver: SliverToBoxAdapter(
                    child: Semantics(
                      header: true,
                      child: ConsoleText(
                        group.isEmpty ? 'Other' : group,
                        role: ConsoleTextRole.controlLabel,
                        weight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
              SliverPadding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                ),
                sliver: SliverList.builder(
                  itemCount: (params.length / lanes).ceil(),
                  itemBuilder: (context, row) => _row(params, row, lanes),
                ),
              ),
            ],
            const SliverToBoxAdapter(
              child: SizedBox(height: AppDesign.spaceMd),
            ),
          ],
        ),
      );
    },
  );

  Widget _row(List<PluginParam> params, int row, int lanes) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: AppDesign.spaceLg,
    children: [
      for (var i = row * lanes; i < (row + 1) * lanes; i++)
        Expanded(
          child: i < params.length
              ? _ParameterControl(
                  key: ValueKey(params[i].id),
                  param: params[i],
                  params: _params,
                )
              : const SizedBox.shrink(),
        ),
    ],
  );
}

class _ParameterControl extends StatelessWidget {
  final PluginParam param;
  final PluginParams params;
  const _ParameterControl({
    super.key,
    required this.param,
    required this.params,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([param.value, param.text]),
    builder: (context, _) {
      final value = param.value.value;
      final text = param.text.value.isEmpty
          ? '${(value * 100).round()}%'
          : param.text.value;
      if (param.readOnly) {
        return ConsoleReadoutRow(label: param.name, value: text);
      }
      if (param.isSwitch) {
        return ConsoleSwitchRow(
          label: param.name,
          value: value >= .5,
          onChanged: (on) => params.move(param, on ? 1 : 0, done: true),
        );
      }
      if (param.choices.isNotEmpty) {
        return Row(
          spacing: AppDesign.spaceSm,
          children: [
            Expanded(child: ConsoleRowName(param.name)),
            Expanded(
              child: ConsoleSelect<int>(
                label: param.name,
                expand: true,
                maxWidth: double.infinity,
                value: param.stepOf(value),
                options: param.choices.indexed.toList(),
                onChanged: (step) =>
                    params.move(param, step / param.steps, done: true),
              ),
            ),
          ],
        );
      }
      return ConsoleSlider(
        headed: true,
        label: param.name,
        text: text,
        value: value,
        min: 0,
        max: 1,
        resetValue: param.initial,
        onChanged: (value) => params.move(param, value, done: false),
        onChangeEnd: (value) => params.move(param, value, done: true),
      );
    },
  );
}
