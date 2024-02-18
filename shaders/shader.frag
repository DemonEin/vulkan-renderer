#version 450

layout(binding = 1) uniform sampler2D textureSampler;

layout(location = 0) in vec3 fragColor;
layout(location = 1) in vec2 fragTextureCoordinates;

layout(location = 0) out vec4 outColor;

void main() {
    // outColor = vec4(fragColor, 1.0);
    outColor = texture(textureSampler, fragTextureCoordinates);
    // outColor = vec4(fragColor * texture(textureSampler, fragTextureCoordinates * 2).rgb, 1.0);
    // outColor = vec4(fragTextureCoordinates, 0.0, 1.0);
}


