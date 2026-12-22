// Manual command and wire checks for one simulated X Air console.
import 'osc.dart';
import 'xair/client.dart';
import 'xair/fx.dart';
import 'xair/groups.dart';
import 'xair/lifecycle.dart';
import 'xair/meters.dart';
import 'xair/processing.dart';
import 'xair/recall.dart';
import 'xair/recorder.dart';
import 'xair/routing.dart';
import 'xair/scenes.dart';
import 'xair/sends.dart';
import 'xair/setup.dart';

Future<void> main(List<String> args) async {
  final options = <String, String>{};
  for (var i = 0; i < args.length; i += 2) {
    require(i + 1 < args.length, 'Expected --option value');
    options[args[i]] = args[i + 1];
  }
  final uri = Uri.parse(options['--ws'] ?? '');
  require(uri.scheme == 'ws' && uri.host == '127.0.0.1', 'Loopback lab only');
  final report = options['--report'];
  require(report != null, '--report is required');
  final model = options['--expected-model'];
  final console = consoles.where((c) => c.name == model).firstOrNull;
  require(console != null, 'Unknown X Air model $model');
  final probe = XairProbe(
    uri,
    console!,
    await openEngine(uri),
  );
  final passes = {
    'processing': probe.processingPass,
    'sends': probe.sendsPass,
    'groups': probe.groupsPass,
    'fx': probe.fxPass,
    'routing': probe.routingPass,
    'scenes': probe.scenesPass,
    'recall': probe.recallPass,
    'recorder': probe.recorderPass,
    'meters': probe.metersPass,
    'setup': probe.setupPass,
    'lifecycle': probe.lifecyclePass,
  };
  final scenario = options['--scenario'];
  require(
    scenario == null || passes.containsKey(scenario),
    'Unknown --scenario; use ${passes.keys.join(', ')}',
  );
  await probe.check('Connect to ${console.name}', probe.attach);
  if (probe.results.single['status'] == 'pass') {
    for (final pass in scenario == null ? passes.values : [passes[scenario]!]) {
      await pass();
    }
  }
  await probe.finish(report!, scenario);
}
