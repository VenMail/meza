allprojects {
    repositories {
        google()
        mavenCentral()
    }
}

val newBuildDir: Directory =
    rootProject.layout.buildDirectory
        .dir("../../build")
        .get()
rootProject.layout.buildDirectory.value(newBuildDir)

subprojects {
    val newSubprojectBuildDir: Directory = newBuildDir.dir(project.name)
    project.layout.buildDirectory.value(newSubprojectBuildDir)
}
subprojects {
    project.evaluationDependsOn(":app")
}

// Compatibility shim — older Flutter plugins (e.g. `record` 4.4.4,
// pinned here to keep the Windows build working with VS 2019's cmake
// 3.20) were authored before AGP 8 made `namespace` mandatory. AGP 8
// still accepts a late `namespace` assignment as long as it happens
// after the Android plugin has been applied. This block walks every
// subproject with an Android plugin and backfills a namespace from the
// legacy `package` attribute in AndroidManifest.xml when one is
// missing — no changes to upstream plugin sources.
subprojects {
    plugins.withId("com.android.library") {
        val ext = extensions.findByName("android") as? com.android.build.gradle.LibraryExtension
        if (ext != null && ext.namespace == null) {
            val manifest = file("src/main/AndroidManifest.xml")
            if (manifest.exists()) {
                val pkg = Regex("""package="([^"]+)"""")
                    .find(manifest.readText())?.groupValues?.get(1)
                if (pkg != null) {
                    ext.namespace = pkg
                    logger.lifecycle(
                        "namespace shim: setting ${project.name}.namespace = $pkg"
                    )
                }
            }
        }
    }
}

tasks.register<Delete>("clean") {
    delete(rootProject.layout.buildDirectory)
}
