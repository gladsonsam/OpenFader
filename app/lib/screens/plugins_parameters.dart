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
  late final PluginParams _params = widget.store.params(widget.slot.id);
  String _query = '';

  @override
  void initState() {
    super.initState();
    widget.store.watch(this);
    _params.refused.addListener(_showRefused);
  }

  @override
  void dispose() {
    widget.store.unwatch(this);
    _params.refused.removeListener(_showRefused);
    _params.dispose();
    super.dispose();
  }

  void _showRefused() {
    final message = _params.refused.value;
    if (message == null || !mounted) return;
    showConsoleFeedback(context, message, problem: true);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([widget.store, _params]),
    builder: (context, _) {
      // It goes with an undo, or when something else is loaded.
      final slot = widget.store.rack.slot(widget.slot.id);
      return PluginDialog(
        title: widget.slot.plugin.name,
        detail: '${widget.place}, ${widget.slot.plugin.detail}',
        actions: PluginHistoryKey.both(widget.store),
        store: widget.store,
        child: slot == null
            ? const ConsoleStatus(
                label: 'This plugin is no longer in the chain',
                icon: Icons.extension_off_outlined,
                framed: false,
              )
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _head(context, slot),
                  const SizedBox(height: AppDesign.spaceMd),
                  Expanded(child: _body(slot)),
                ],
              ),
      );
    },
  );

  Widget _head(BuildContext context, PluginSlot slot) {
    final store = widget.store;
    return ConsoleSections(
      children: [
        Padding(
          padding: AppDesign.panelPadding,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceSm,
            children: [
              ConsoleKeys(
                children: [
                  ConsoleSwitchRow(
                    label: 'In use',
                    semanticLabel: 'Use ${slot.plugin.name}',
                    value: !slot.bypassed,
                    onChanged: (on) => changePlugins(
                      context,
                      () => store.setBypass(slot.id, !on),
                    ),
                  ),
                  if (!slot.missing)
                    ConsoleKey(
                      label: 'Presets',
                      expand: true,
                      onPressed: () => showPluginPresets(context, store, slot),
                    ),
                  if (slot.mayHaveWindow && store.local)
                    ConsoleKey(
                      label: 'Window',
                      icon: Icons.open_in_new,
                      expand: true,
                      toggle: true,
                      outlined: true,
                      on: slot.windowOpen,
                      onPressed: !slot.hasWindow
                          ? null
                          : () => changePlugins(
                              context,
                              () => store.setWindow(slot.id, !slot.windowOpen),
                            ),
                      unavailableReason: 'This plugin is not running yet.',
                    ),
                ],
              ),
              // Also over a short list: the length is not known at first.
              if (!slot.missing)
                PluginSearch(
                  label: 'Search parameters',
                  onChanged: (query) => setState(() => _query = query),
                ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _body(PluginSlot slot) {
    if (slot.missing) {
      return const ConsoleStatus(
        label: 'Not installed',
        detail: 'Its settings are kept. It works again once it is installed.',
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
              : () =>
                    changePlugins(context, () => widget.store.restart(slot.id)),
        ),
      );
    }
    if (list == null || !slot.loaded) {
      return const ConsoleStatus(
        label: 'Loading parameters',
        icon: Icons.extension_outlined,
        loading: true,
        framed: false,
      );
    }
    final shown = [
      for (final param in list)
        if (_query.isEmpty ||
            '${param.group} ${param.name}'.toLowerCase().contains(_query))
          param,
    ];
    if (shown.isEmpty) {
      return ConsoleStatus(
        label: list.isEmpty
            ? 'This plugin has no parameters'
            : 'No parameter with this name',
        icon: Icons.tune_rounded,
        framed: false,
      );
    }
    return LayoutBuilder(
      builder: (context, box) {
        // Large text needs the whole width sooner.
        final least = MediaQuery.textScalerOf(context)
            .scale(AppDesign.narrowBreakpoint);
        final lanes = box.maxWidth < least ? 1 : 2;
        final groups = <String, List<PluginParam>>{};
        for (final param in shown) {
          (groups[param.group] ??= []).add(param);
        }
        // Only the rows in sight are built; there can be hundreds.
        return ConsoleMoreBelow(
          child: CustomScrollView(
            slivers: [
              for (final (index, MapEntry(key: group, value: params))
                  in groups.entries.indexed) ...[
                if (index > 0)
                  const SliverToBoxAdapter(
                    child: SizedBox(height: AppDesign.spaceMd),
                  ),
                ConsoleGroupSliver(
                  title: group.isEmpty ? 'Parameters' : group,
                  sliver: SliverList.builder(
                    itemCount: (params.length / lanes).ceil(),
                    itemBuilder: (context, row) => _row(params, row, lanes),
                  ),
                ),
              ],
            ],
          ),
        );
      },
    );
  }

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
