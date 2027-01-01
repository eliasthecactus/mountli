import static java.nio.charset.StandardCharsets.UTF_8;

import java.io.IOException;
import java.net.URI;
import java.nio.file.FileSystem;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HexFormat;
import java.util.List;
import org.cryptomator.cryptofs.CryptoFileSystemProperties;
import org.cryptomator.cryptofs.CryptoFileSystemProvider;
import org.cryptomator.cryptofs.VaultConfig;
import org.cryptomator.cryptofs.health.api.DiagnosticResult;
import org.cryptomator.cryptofs.health.api.HealthCheck;
import org.cryptomator.cryptolib.api.CryptorProvider;
import org.cryptomator.cryptolib.api.Masterkey;
import org.cryptomator.cryptolib.api.MasterkeyLoader;
import org.cryptomator.cryptolib.common.MasterkeyFileAccess;

/**
 * Does with the official library what cryptofs.rs does with Mountli: takes steps on a vault, writes down everything that
 * is in it then, and lets the library look for damage.
 */
class Check {
	static final SecureRandom RANDOM = new SecureRandom();
	static final MasterkeyFileAccess ACCESS = new MasterkeyFileAccess(new byte[0], RANDOM);

	/** The folder of the vault, its password, a file with steps, and a file for everything that is in the vault. */
	public static void main(String[] args) throws Exception {
		Path vault = Path.of(args[0]);
		Path locked = vault.resolve("masterkey.cryptomator");
		MasterkeyLoader loader = id -> ACCESS.load(locked, args[1]);
		List<String> steps = new ArrayList<>(Files.readAllLines(Path.of(args[2]), UTF_8));
		if (!steps.isEmpty() && steps.getFirst().startsWith("new\t")) {
			var combo = CryptorProvider.Scheme.valueOf(steps.removeFirst().split("\t")[1]);
			ACCESS.persist(Masterkey.generate(RANDOM), locked, args[1]);
			var properties = CryptoFileSystemProperties.cryptoFileSystemProperties() //
					.withKeyLoader(loader).withCipherCombo(combo).build();
			CryptoFileSystemProvider.initialize(vault, properties, URI.create("masterkeyfile:masterkey.cryptomator"));
		}
		var properties = CryptoFileSystemProperties.cryptoFileSystemProperties().withKeyLoader(loader).build();
		try (FileSystem files = CryptoFileSystemProvider.newFileSystem(vault, properties)) {
			for (String step : steps) {
				take(files, step.split("\t"));
			}
			Files.write(Path.of(args[3]), all(files), UTF_8);
		}
		findDamage(vault, loader);
	}

	static void take(FileSystem files, String[] step) throws IOException {
		Path path = files.getPath(step[1]);
		switch (step[0]) {
			case "folder" -> Files.createDirectory(path);
			case "file" -> Files.write(path, content(Integer.parseInt(step[2]), Integer.parseInt(step[3])));
			case "move" -> Files.move(path, files.getPath(step[2]));
			case "delete" -> {
				try (var found = Files.walk(path)) {
					for (Path file : found.sorted(Comparator.reverseOrder()).toList()) {
						Files.delete(file);
					}
				}
			}
			default -> throw new IllegalArgumentException(step[0]);
		}
	}

	/** The same bytes as in cryptofs.rs. */
	static byte[] content(int size, int seed) {
		byte[] content = new byte[size];
		for (int at = 0; at < size; at++) {
			content[at] = (byte) (at * 31 + (at >> 8) + seed);
		}
		return content;
	}

	static List<String> all(FileSystem files) throws Exception {
		List<String> lines = new ArrayList<>();
		try (var found = Files.walk(files.getPath("/"))) {
			for (Path path : found.toList()) {
				if (Files.isDirectory(path)) {
					lines.add(path + "\tfolder");
				} else {
					byte[] content = Files.readAllBytes(path);
					String sum = HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(content));
					lines.add(path + "\t" + Files.size(path) + "\t" + sum);
				}
			}
		}
		return lines;
	}

	static void findDamage(Path vault, MasterkeyLoader loader) throws Exception {
		var unverified = VaultConfig.decode(Files.readString(vault.resolve("vault.cryptomator")));
		List<String> found = new ArrayList<>();
		var checks = HealthCheck.allChecks();
		if (checks.size() < 3) {
			throw new IllegalStateException("the checks of the library are missing: " + checks);
		}
		try (Masterkey key = loader.loadKey(unverified.getKeyId())) {
			var config = unverified.verify(key.getEncoded(), 8);
			try (var cryptor = CryptorProvider.forScheme(config.getCipherCombo()).provide(key.copy(), RANDOM)) {
				for (HealthCheck check : checks) {
					check.check(vault, config, key, cryptor, result -> {
						if (result.getSeverity() != DiagnosticResult.Severity.GOOD) {
							found.add(check.name() + ": " + result.getSeverity() + " " + result);
						}
					});
				}
			}
		}
		if (!found.isEmpty()) {
			found.forEach(System.err::println);
			System.exit(3);
		}
	}
}
